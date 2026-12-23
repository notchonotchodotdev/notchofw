import { definePlugin, Text, useDisplay } from "@notcho/sdk";

function Greeting() {
  const display = useDisplay();
  return <Text>{`Hello on ${display.width} pt`}</Text>;
}

export default definePlugin({ compact: { leading: Greeting } });
