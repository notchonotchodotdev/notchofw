import { Button, definePlugin, Stack, Text, useState } from "@notcho/sdk";

function Clock() {
  const [now, setNow] = useState("Not read");
  return (
    <Stack>
      <Text>{now}</Text>
      <Button label="Read" onPress={() => setNow(new Date().toISOString())} />
    </Stack>
  );
}

export default definePlugin({ expanded: Clock });
