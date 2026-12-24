import { Button, DateText, definePlugin, Icon, notch, Stack, store, Text, useStore } from "@notcho/sdk";

// A store, not useState: the compact and expanded slots are separate components, and both read it.
const pinned = store(false);

function Expanded() {
  const isPinned = useStore(pinned);
  const togglePin = () => {
    pinned.set(!isPinned);
    // An active plugin owns the compact slots beside the notch (spec §9.3).
    void notch.setActive(!isPinned);
  };
  return (
    <Stack spacing={8} padding={16}>
      <Text style="headline">Hello from the notch</Text>
      <DateText style="clock" />
      <Button label={isPinned ? "Unpin the clock" : "Pin the clock"} onPress={togglePin} />
    </Stack>
  );
}

export default definePlugin({
  compact: { leading: () => <Icon name="sun" color="yellow" />, trailing: () => <DateText style="clock" /> },
  expanded: Expanded,
});
