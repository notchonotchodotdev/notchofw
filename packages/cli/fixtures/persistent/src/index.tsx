import { definePlugin, Text } from "@notcho/sdk";

// Always active at the lowest priority, so any other plugin that wants the compact slots wins them.
export default definePlugin({
  compact: { leading: () => <Text>Persistent</Text>, trailing: () => <Text>ambient</Text> },
  expanded: () => <Text>A persistent ambient plugin.</Text>,
});
