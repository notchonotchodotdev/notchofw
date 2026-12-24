import { Button, definePlugin, notch, Stack, Text } from "@notcho/sdk";

function Alert() {
  return (
    <Stack>
      <Text>Expands the notch on its own, as an alert does.</Text>
      <Button label="Alert in 3 s" onPress={() => void setTimeout(() => void notch.expand({ duration: 3000 }), 3000)} />
    </Stack>
  );
}

export default definePlugin({
  compact: { leading: () => <Text>Alert</Text> },
  expanded: Alert,
  onLoad: () => void notch.expand({ duration: 3000 }),
});
