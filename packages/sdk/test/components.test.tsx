import { describe, expect, expectTypeOf, it } from "vitest";
import type { ComponentProps } from "../src/components.ts";
import * as components from "../src/components.ts";
import {
  Button,
  DateText,
  Divider,
  Icon,
  Image,
  List,
  Menu,
  MenuItem,
  Overlay,
  Pressable,
  ProgressBar,
  ProgressRing,
  Slider,
  Spacer,
  Sparkline,
  Stack,
  Text,
  TextField,
  Toggle,
} from "../src/components.ts";
import type { ButtonProps, StackProps } from "../src/protocol.ts";

// Type tests: tsc (`bun run check`) fails if an `@ts-expect-error` line is accepted, or a valid line rejected.
describe("component props are typed from the generated protocol types", () => {
  it("accepts every component with valid props", () => {
    void (
      <Stack direction="row" spacing={4} align="center" justify="between" accessibilityHidden>
        <Overlay align="topStart">
          <Spacer minLength={2} />
        </Overlay>
        <Divider />
        <Text value="a" style="headline" color="orange" lines={2} weight="bold" />
        <Text value="A long song title" marquee />
        <Text value="A long song title" marquee={{ speed: 20, delay: 0 }} />
        <Text value="A long song title" marquee={{}} />
        <Text>
          a {"b"} {null} {false}
        </Text>
        <DateText date={1} style="timer" countsDown />
        <DateText style="clock" />
        <Icon name="timer" size={16} color="#fff" />
        <Icon name="circle-filled" animation="pulse" />
        <Stack animation="shimmer" />
        <Stack animation="none" />
        <Image src="a.png" width={1} height={1} fit="cover" radius={2} />
        <Button label="Go" variant="primary" onPress={() => {}} />
        <Button icon="play" accessibilityLabel="Play" />
        <Button label="Play" icon="play" />
        <Toggle value label="On" onChange={(on: boolean) => on} />
        <Slider value={1} min={0} max={2} step={1} onChange={(n: number) => n} onCommit={(n: number) => n} accessibilityLabel="Volume" />
        <ProgressBar value={0.5} color="green" />
        <ProgressBar />
        <ProgressRing value={0.5} size={20} lineWidth={3} color="red" />
        <TextField value="" placeholder="Name" onChange={(s: string) => s} onSubmit={(s: string) => s} />
        <List>{[<Text key="a" value="a" />]}</List>
        <Pressable onPress={() => {}} disabled={false} accessibilityLabel="Row">
          <Pressable onPress={() => {}}>
            <Text value="inner" />
          </Pressable>
          <Button label="Go" onPress={() => {}} />
        </Pressable>
        <Pressable />
        <Sparkline values={[1, 3, 2]} kind="bar" color="green" lineWidth={2} fill min={0} max={4} />
        <Sparkline values={[]} />
        <Menu label="Sort">
          <MenuItem label="Name" icon="check" onSelect={() => {}} />
          <MenuItem label="Delete" icon="trash" destructive disabled={false} onSelect={() => {}} />
        </Menu>
        <Menu icon="more-horizontal" accessibilityLabel="More" />
        <Menu label="More" icon="more-horizontal" />
      </Stack>
    );
  });

  it("names each component by its wire type", () => {
    expect(Object.entries(components).filter(([name, tag]) => name !== tag)).toEqual([]);
    expect(Object.keys(components)).toHaveLength(19);
  });

  it("reuses the generated prop types", () => {
    expectTypeOf<ComponentProps<"Stack">>().toExtend<StackProps>();
    expectTypeOf<ComponentProps<"Button">>().toExtend<ButtonProps>();
  });

  it("rejects invalid props", () => {
    // @ts-expect-error direction is row or column
    void (<Stack direction="diagonal" />);
    // @ts-expect-error spacing is a number
    void (<Stack spacing="4" />);
    // @ts-expect-error align is start, center, end or stretch
    void (<Stack align="middle" />);
    // @ts-expect-error justify has no around
    void (<Stack justify="around" />);
    // @ts-expect-error accessibilityHidden is a boolean
    void (<Stack accessibilityHidden="yes" />);
    // @ts-expect-error unknown prop
    void (<Stack gap={4} />);
    // @ts-expect-error Overlay.align is a corner or edge
    void (<Overlay align="left" />);
    // @ts-expect-error minLength is a number
    void (<Spacer minLength="1" />);
    // @ts-expect-error Text needs a value or text children
    void (<Text />);
    // @ts-expect-error value is a string
    void (<Text value={1} />);
    // @ts-expect-error a number is not a text child
    void (<Text>{1}</Text>);
    // @ts-expect-error value or children, not both
    void (<Text value="a">b</Text>);
    // @ts-expect-error style is a text style
    void (<Text value="a" style="huge" />);
    // @ts-expect-error weight is a weight name
    void (<Text value="a" weight={700} />);
    // @ts-expect-error lines is a number
    void (<Text value="a" lines="2" />);
    // @ts-expect-error color is a string
    void (<Text value="a" color={1} />);
    // @ts-expect-error DateText needs a style
    void (<DateText date={1} />);
    // @ts-expect-error date is epoch ms
    void (<DateText date="today" style="time" />);
    // @ts-expect-error countsDown is a boolean
    void (<DateText style="timer" countsDown="yes" />);
    // @ts-expect-error Icon needs a name
    void (<Icon />);
    // @ts-expect-error an icon name comes from the curated set
    void (<Icon name="nope" />);
    // @ts-expect-error a button's icon comes from the curated set too
    void (<Button icon="nope" accessibilityLabel="Nope" />);
    // @ts-expect-error size is a number
    void (<Icon name="x" size="big" />);
    // @ts-expect-error Image needs a src
    void (<Image width={1} />);
    // @ts-expect-error fit is contain or cover
    void (<Image src="a.png" fit="fill" />);
    // @ts-expect-error radius is a number
    void (<Image src="a.png" radius="2" />);
    // @ts-expect-error variant is a variant name
    void (<Button label="a" variant="danger" />);
    // @ts-expect-error an icon-only Button needs an accessibilityLabel
    void (<Button icon="play" />);
    // @ts-expect-error a Button needs a label or an icon
    void (<Button accessibilityLabel="a" />);
    // @ts-expect-error onPress takes no value
    void (<Button label="a" onPress={(n: number) => n} />);
    // @ts-expect-error a Pressable's onPress takes no value either
    void (<Pressable onPress={(n: number) => n} />);
    // @ts-expect-error disabled is true or false
    void (<Pressable disabled="yes" />);
    // @ts-expect-error Toggle needs a label
    void (<Toggle value />);
    // @ts-expect-error Toggle.onChange gets a boolean
    void (<Toggle value label="a" onChange={(s: string) => s} />);
    // @ts-expect-error Slider needs min and max
    void (<Slider value={1} />);
    // @ts-expect-error step is a number
    void (<Slider value={1} min={0} max={2} step="1" />);
    // @ts-expect-error Slider.onCommit gets a number
    void (<Slider value={1} min={0} max={2} onCommit={(s: string) => s} />);
    // @ts-expect-error ProgressBar.value is a number
    void (<ProgressBar value="half" />);
    // @ts-expect-error lineWidth is a number
    void (<ProgressRing lineWidth="3" />);
    // @ts-expect-error animation is none, shimmer or pulse
    void (<Stack animation="bounce" />);
    // @ts-expect-error only Stack and Icon take an animation
    void (<Text value="a" animation="pulse" />);
    // @ts-expect-error marquee is true, false or its options
    void (<Text value="a" marquee="yes" />);
    // @ts-expect-error a marquee's speed is a number
    void (<Text value="a" marquee={{ speed: "fast" }} />);
    // @ts-expect-error a Sparkline needs its values
    void (<Sparkline />);
    // @ts-expect-error its values are numbers
    void (<Sparkline values={["1"]} />);
    // @ts-expect-error kind is line or bar
    void (<Sparkline values={[]} kind="pie" />);
    // @ts-expect-error a Sparkline takes no children
    void (<Sparkline values={[]}>{<Divider />}</Sparkline>);
    // @ts-expect-error a Menu needs a label or an icon
    void (<Menu />);
    // @ts-expect-error an icon-only Menu needs an accessibility label
    void (<Menu icon="more-horizontal" />);
    // @ts-expect-error a MenuItem needs a label
    void (<MenuItem onSelect={() => {}} />);
    // @ts-expect-error onSelect takes no value
    void (<MenuItem label="a" onSelect={(n: number) => n} />);
    // @ts-expect-error a MenuItem takes no children
    void (<MenuItem label="a">{<Divider />}</MenuItem>);
    // @ts-expect-error TextField needs a value
    void (<TextField placeholder="a" />);
    // @ts-expect-error TextField.onSubmit gets a string
    void (<TextField value="" onSubmit={(n: number) => n} />);
    // @ts-expect-error accessibilityLabel is a string
    void (<TextField value="" accessibilityLabel={1} />);
    // @ts-expect-error only Stack, Overlay and List take children
    void (<Icon name="x">{<Divider />}</Icon>);
    // @ts-expect-error handlers only on interactive components
    void (<Icon name="x" onPress={() => {}} />);
    // @ts-expect-error a key is a string or number
    void (<Divider key={{}} />);
  });
});
