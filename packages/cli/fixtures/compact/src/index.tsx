import { definePlugin, notch, Text } from "@notcho/sdk";

// Asks for the compact slots as soon as it loads and keeps them, to test priority against other plugins.
export default definePlugin({
  compact: { leading: () => <Text>Compact</Text>, trailing: () => <Text>progress</Text> },
  expanded: () => <Text>An on-demand progress plugin that stays active.</Text>,
  onLoad: () => notch.setActive(true),
});
