/** @jsxImportSource @notcho/sdk */
import {
  Button,
  type Child,
  DateText,
  Divider,
  definePlugin,
  Icon,
  Image,
  List,
  Overlay,
  Pressable,
  ProgressBar,
  ProgressRing,
  Slider,
  Spacer,
  Stack,
  store,
  Text,
  TextField,
  Toggle,
  useState,
  useStore,
} from "@notcho/sdk";
import {
  Avatar,
  Badge,
  Card,
  Checkbox,
  Chip,
  Countdown,
  Gauge,
  Grid,
  InlineAlert,
  Link,
  LiveDot,
  MediaControls,
  Radio,
  RadioGroup,
  Section,
  SegmentedControl,
  Skeleton,
  Spinner,
  Stat,
  Stepper,
  Tabs,
  type ThemeOverrides,
  ThemeProvider,
  Toast,
  useTheme,
} from "@notcho/ui";

// Every built-in component and every @notcho/ui component, in each variant and slot (docs/ui.md). The panel has a page
// per group and a switch to a custom theme; its compact slots show what fits beside the notch.

/** A theme unlike the default: warm colours, squarer corners. */
export const CUSTOM_THEME = {
  colors: {
    accent: "#FFB547",
    info: "#7AB8FF",
    success: "#6EE7A0",
    warning: "#FFD60A",
    danger: "#FF6B6B",
    surfaceRaised: "#2A2438",
    border: "#4B3F63",
  },
  radius: { sm: 2, md: 4, lg: 6 },
} satisfies ThemeOverrides;

/** Whether the custom theme is on; a store, so the compact slots follow the panel's switch. */
const custom = store(false);

const TONES = ["danger", "accent", "info", "success", "warning"] as const;
const ALERT_TONES = ["info", "success", "warning", "danger"] as const;
const TEXT_STYLES = ["largeTitle", "title", "headline", "body", "callout", "subheadline", "footnote", "caption"] as const;
const WEIGHTS = ["regular", "medium", "semibold", "bold"] as const;
const BUTTONS = ["primary", "secondary", "plain", "destructive"] as const;
const JUSTIFY = ["start", "center", "end", "between"] as const;
const ALIGN = ["start", "center", "end", "stretch"] as const;
const OVERLAY_ALIGN = ["topStart", "top", "topEnd", "start", "center", "end", "bottomStart", "bottom", "bottomEnd"] as const;
const PHOTO = "assets/photo.png";
const MINUTE = 60_000;

/** A caption over a specimen. */
function Labelled({ label, children }: { label: string; children?: Child }) {
  const t = useTheme();
  return (
    <Stack spacing={t.space.sm}>
      <Text value={label} style={t.text.caption.style} color={t.colors.muted} />
      {children}
    </Stack>
  );
}

/** A small filled box, to show where a layout puts its children. */
const Swatch = ({ size = 12 }: { size?: number }) => <Stack width={size} height={size} background={useTheme().colors.accent} radius={2} />;

/** Every badge tone and both chips in a row: the render corpus's theme cases. */
export function Tones() {
  const [selected, setSelected] = useState(true);
  return (
    <Stack direction="row" spacing={8} align="center">
      {TONES.map((tone) => (
        <Badge key={tone} value={3} tone={tone} />
      ))}
      <Chip label="Tag" icon="star" />
      <Chip label="Filter" selected={selected} onPress={() => setSelected((s) => !s)} />
    </Stack>
  );
}

/** A segmented control and a checkbox in a row: the render corpus's right-to-left case. */
export function Choices() {
  const [view, setView] = useState("day");
  const [done, setDone] = useState(true);
  const options = [
    { value: "day", label: "Day" },
    { value: "week", label: "Week" },
    { value: "month", label: "Month", disabled: true },
  ];
  return (
    <Stack direction="row" spacing={12} align="center">
      <SegmentedControl options={options} value={view} onChange={setView} />
      <Checkbox label="Done" checked={done} onChange={setDone} />
    </Stack>
  );
}

function LayoutPage() {
  return (
    <List>
      <Labelled key="justify" label="Stack: a row with each justify">
        {JUSTIFY.map((justify) => (
          <Stack key={justify} direction="row" spacing={4} justify={justify} width={160} borderWidth={1}>
            <Swatch />
            <Swatch />
          </Stack>
        ))}
      </Labelled>
      <Labelled key="align" label="Stack: a column with each align">
        <Stack direction="row" spacing={8}>
          {ALIGN.map((align) => (
            <Stack key={align} spacing={2} align={align} width={40} borderWidth={1}>
              <Swatch size={8} />
              <Swatch />
            </Stack>
          ))}
        </Stack>
      </Labelled>
      <Labelled key="overlay" label="Overlay: each align">
        <Stack direction="row" spacing={4}>
          {OVERLAY_ALIGN.map((align) => (
            <Overlay key={align} align={align} width={28} height={28} borderWidth={1}>
              <Swatch size={8} />
            </Overlay>
          ))}
        </Stack>
      </Labelled>
      <Labelled key="box" label="Box style">
        <Stack direction="row" spacing={8}>
          <Stack padding={8} background="#2C2C2E" radius={12}>
            <Text value="Background" />
          </Stack>
          <Stack padding={8} borderColor="orange" borderWidth={2} radius={4}>
            <Text value="Border" />
          </Stack>
          <Stack padding={8} background="blue" opacity={0.5}>
            <Text value="Opacity" />
          </Stack>
        </Stack>
      </Labelled>
      <Labelled key="spacer" label="Spacer and Divider">
        <Stack direction="row" width={200}>
          <Text value="Start" />
          <Spacer minLength={8} />
          <Text value="End" />
        </Stack>
        <Divider />
      </Labelled>
    </List>
  );
}

function ContentPage() {
  return (
    <List>
      <Labelled key="styles" label="Text: each style">
        {TEXT_STYLES.map((style) => (
          <Text key={style} value={style} style={style} />
        ))}
      </Labelled>
      <Labelled key="weights" label="Text: each weight, colour, lines and digits">
        <Stack direction="row" spacing={8}>
          {WEIGHTS.map((weight) => (
            <Text key={weight} value={weight} weight={weight} />
          ))}
        </Stack>
        <Text value="A long line cut to one line, however much text follows it here" lines={1} color="secondary" width={200} />
        <Text value="1,234.50" tabularDigits color="#7AB8FF" />
      </Labelled>
      <Labelled key="dates" label="DateText: clock, time, timer, relative">
        <Stack direction="row" spacing={12}>
          <DateText style="clock" />
          <DateText style="time" date={0} />
          <DateText style="timer" date={25 * MINUTE} countsDown weight="semibold" />
          <DateText style="relative" date={-5 * MINUTE} textStyle="caption" />
        </Stack>
      </Labelled>
      <Labelled key="icons" label="Icon and Image">
        <Stack direction="row" spacing={8} align="center">
          <Icon name="star" size={12} />
          <Icon name="bell" />
          <Icon name="heart" size={24} color="red" />
          <Icon name="circle-filled" size={8} color="green" />
          <Image
            src={PHOTO}
            width={48}
            height={32}
            fit="contain"
            accessibilityRole="image"
            accessibilityValue="A sample photo, contained"
          />
          <Image
            src={PHOTO}
            width={48}
            height={32}
            fit="cover"
            radius={8}
            accessibilityRole="image"
            accessibilityValue="A sample photo, covering"
          />
        </Stack>
      </Labelled>
      <Labelled key="progress" label="ProgressBar and ProgressRing">
        <ProgressBar value={0.6} width={200} />
        <ProgressBar width={200} color="orange" />
        <Stack direction="row" spacing={8}>
          <ProgressRing value={0.3} />
          <ProgressRing value={0.8} size={32} lineWidth={5} color="green" />
          <ProgressRing />
        </Stack>
      </Labelled>
    </List>
  );
}

function ControlsPage() {
  const [on, setOn] = useState(true);
  const [level, setLevel] = useState(4);
  const [note, setNote] = useState("");
  const [presses, setPresses] = useState(0);
  const press = () => setPresses((n) => n + 1);
  return (
    <List>
      <Labelled key="buttons" label={`Button: each variant (${presses} presses)`}>
        <Stack direction="row" spacing={8}>
          {BUTTONS.map((variant) => (
            <Button key={variant} label={variant} variant={variant} onPress={press} />
          ))}
        </Stack>
        <Stack direction="row" spacing={8}>
          <Button icon="play" accessibilityLabel="Play" onPress={press} />
          <Button label="Tinted" icon="star" variant="primary" color="#FFB547" onPress={press} />
          <Button label="No handler" />
        </Stack>
      </Labelled>
      <Labelled key="pressable" label="Pressable: enabled and disabled">
        <Stack direction="row" spacing={8}>
          <Pressable onPress={press} accessibilityLabel="Enabled">
            <Stack padding={6} background="#2C2C2E" radius={100}>
              <Text value="Enabled" />
            </Stack>
          </Pressable>
          <Pressable disabled onPress={press} accessibilityLabel="Disabled">
            <Stack padding={6} background="#2C2C2E" radius={100} opacity={0.5}>
              <Text value="Disabled" />
            </Stack>
          </Pressable>
        </Stack>
      </Labelled>
      <Labelled key="inputs" label="Toggle, Slider and TextField">
        <Toggle label="Notifications" value={on} onChange={setOn} />
        <Slider value={level} min={0} max={10} step={1} accessibilityLabel="Level" onChange={setLevel} onCommit={setLevel} width={200} />
        <Slider value={level} min={0} max={10} color="orange" accessibilityLabel="Level, continuous" onChange={setLevel} width={200} />
        <TextField
          value={note}
          placeholder="Quick note"
          accessibilityLabel="Note"
          onChange={setNote}
          onSubmit={() => setNote("")}
          width={200}
        />
      </Labelled>
    </List>
  );
}

function DisplayPage() {
  return (
    <List>
      <Labelled key="badges" label="Badge and Chip: each tone, a count, 99+ and a label (0 hides it)">
        <Tones />
        <Stack direction="row" spacing={8}>
          <Badge value={0} />
          <Badge value={100} />
          <Badge value="New" tone="accent" />
        </Stack>
      </Labelled>
      <Labelled key="cards" label="Card: raised and outline; Section">
        <Stack direction="row" spacing={8}>
          <Card>
            <Text value="Raised" />
          </Card>
          <Card variant="outline">
            <Text value="Outline" />
          </Card>
          <Section title="Section">
            <Text value="In a card" />
          </Section>
        </Stack>
      </Labelled>
      <Labelled key="avatars" label="Avatar: md and sm, a picture, one word, no name; Link">
        <Stack direction="row" spacing={8} align="center">
          <Avatar name="Ada Lovelace" src={PHOTO} />
          <Avatar name="Ada Lovelace" />
          <Avatar name="Grace" size="sm" />
          <Avatar name="" size="sm" />
          <Link href="https://notchonotcho.dev" label="Docs" />
        </Stack>
      </Labelled>
    </List>
  );
}

function FeedbackPage() {
  const [toast, setToast] = useState(true);
  const [endsAt] = useState(() => Date.now() + 10 * MINUTE);
  return (
    <List>
      <Labelled key="busy" label="Spinner: sm, md, lg; Countdown; Skeleton; LiveDot">
        <Stack direction="row" spacing={12} align="center">
          <Spinner label="Small" size="sm" />
          <Spinner label="Medium" />
          <Spinner label="Large" size="lg" />
          <Countdown endsAt={endsAt} label="Stand-up" warnWithin={5 * MINUTE} />
          <Skeleton width={80} />
          <LiveDot label="Recording" />
        </Stack>
      </Labelled>
      <Labelled key="alerts" label="InlineAlert: each tone; Toast">
        {ALERT_TONES.map((tone) => (
          <InlineAlert key={tone} tone={tone} title={tone} message="A message" action={{ label: "Retry", onPress: () => setToast(true) }} />
        ))}
        {toast ? (
          <Toast tone="success" title="Copied" onDismiss={() => setToast(false)} />
        ) : (
          <Button label="Show the toast" onPress={() => setToast(true)} />
        )}
      </Labelled>
    </List>
  );
}

function SelectionPage() {
  const [size, setSize] = useState("m");
  const [minutes, setMinutes] = useState(25);
  const [tab, setTab] = useState("today");
  return (
    <List>
      <Labelled key="choices" label="SegmentedControl and Checkbox">
        <Choices />
        <Checkbox label="Disabled" checked={false} onChange={() => {}} disabled />
      </Labelled>
      <Labelled key="radios" label="RadioGroup">
        <RadioGroup value={size} onChange={setSize}>
          <Radio value="s" label="Small" />
          <Radio value="m" label="Medium" />
          <Radio value="l" label="Large" disabled />
        </RadioGroup>
      </Labelled>
      <Labelled key="stepper" label="Stepper and Tabs">
        <Stepper label="Minutes" value={minutes} min={5} max={60} step={5} onChange={setMinutes} />
        <Tabs
          value={tab}
          onChange={setTab}
          pages={[
            { value: "today", label: "Today", content: <Text value="Today's page" /> },
            { value: "week", label: "Week", content: <Text value="This week's page" /> },
            { value: "later", label: "Later", content: <Text value="Later" />, disabled: true },
          ]}
        />
      </Labelled>
    </List>
  );
}

function WidgetsPage() {
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(42);
  return (
    <List>
      <Labelled key="gauges" label="Gauge: the accent, past each threshold, held at 1, and a display text">
        <Stack direction="row" spacing={12} align="center">
          {[0.4, 0.75, 0.95, 1.4].map((value) => (
            <Gauge
              key={value}
              value={value}
              label="CPU"
              thresholds={[
                { at: 0.7, tone: "warning" },
                { at: 0.9, tone: "danger" },
              ]}
            />
          ))}
          <Gauge value={0.5} label="Battery" display="5h" size={48} />
        </Stack>
      </Labelled>
      <Labelled key="stats" label="Stat: a rise, a fall and no change">
        <Stack direction="row" spacing={16}>
          <Stat label="Visitors" value="1,204" delta={0.12} />
          <Stat label="Errors" value="3" delta={-2} deltaStyle="decimal" />
          <Stat label="Uptime" value="99.9%" delta={0} />
        </Stack>
      </Labelled>
      <Labelled key="media" label="MediaControls: artwork and a scrubber; none of either">
        <MediaControls
          title="A song title long enough to scroll in its box"
          subtitle="The Bezels"
          artwork={PHOTO}
          playing={playing}
          onPlayPause={() => setPlaying((p) => !p)}
          onNext={() => setPosition(0)}
          onPrevious={() => setPosition(0)}
          position={position}
          duration={215}
          onSeek={setPosition}
        />
        <MediaControls title="A podcast" playing={false} onPlayPause={() => {}} />
      </Labelled>
      <Labelled key="grid" label="Grid: three columns, the last row padded">
        <Grid columns={3} width={200}>
          {(["mail", "calendar", "music", "settings", "globe"] as const).map((name) => (
            <Icon key={name} name={name} size={24} />
          ))}
        </Grid>
      </Labelled>
    </List>
  );
}

const PAGES = [
  { value: "layout", label: "Layout", content: <LayoutPage /> },
  { value: "content", label: "Content", content: <ContentPage /> },
  { value: "controls", label: "Controls", content: <ControlsPage /> },
  { value: "display", label: "Display", content: <DisplayPage /> },
  { value: "feedback", label: "Feedback", content: <FeedbackPage /> },
  { value: "selection", label: "Selection", content: <SelectionPage /> },
  { value: "widgets", label: "Widgets", content: <WidgetsPage /> },
];

/** The theme the switch picked, for `children`. */
function Themed({ children }: { children?: Child }) {
  return <ThemeProvider theme={useStore(custom) ? CUSTOM_THEME : {}}>{children}</ThemeProvider>;
}

function Panel() {
  const t = useTheme();
  const [page, setPage] = useState("layout");
  const themes = [
    { value: "dark", label: "Dark" },
    { value: "custom", label: "Custom" },
  ];
  return (
    <Stack spacing={t.space.md} grow={1}>
      <Stack direction="row" align="center">
        <Text value="Gallery" style={t.text.title.style} weight={t.text.title.weight} accessibilityRole="header" />
        <Spacer />
        <SegmentedControl
          options={themes}
          value={useStore(custom) ? "custom" : "dark"}
          onChange={(theme) => custom.set(theme === "custom")}
        />
      </Stack>
      <Tabs pages={PAGES} value={page} onChange={setPage} grow={1} />
    </Stack>
  );
}

/** The expanded panel: a page per component group, in the theme the switch picked. */
export const Gallery = () => (
  <Themed>
    <Panel />
  </Themed>
);

/** An icon in the theme's accent and a small spinner. */
const Busy = () => (
  <Stack direction="row" spacing={4} align="center">
    <Icon name="star" color={useTheme().colors.accent} />
    <Spinner label="Loading" size="sm" />
  </Stack>
);

/** Beside the notch, left: an icon and a small spinner. */
export const CompactLeading = () => (
  <Themed>
    <Busy />
  </Themed>
);

/** Beside the notch, right: a small avatar and a badge past 99. */
export const CompactTrailing = () => (
  <Themed>
    <Stack direction="row" spacing={4} align="center">
      <Avatar name="Ada Lovelace" src={PHOTO} size="sm" />
      <Badge value={100} />
    </Stack>
  </Themed>
);

export default definePlugin({
  compact: { leading: CompactLeading, trailing: CompactTrailing },
  expanded: Gallery,
  expandedSize: "large",
});
