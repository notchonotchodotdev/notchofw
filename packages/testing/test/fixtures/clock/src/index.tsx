import { Button, definePlugin, Stack, Text, useState } from "@notcho/sdk";

function Clock() {
  const [now, setNow] = useState(`Loaded ${new Date().toISOString()}`);
  return (
    <Stack>
      <Text>{now}</Text>
      <Button label="Read" onPress={() => setNow(new Date().toISOString())} />
    </Stack>
  );
}

export default definePlugin({ expanded: Clock });
