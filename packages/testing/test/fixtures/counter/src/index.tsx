import { Button, definePlugin, Stack, Text, useState } from "@notcho/sdk";

function Counter() {
  const [count, setCount] = useState(0);
  return (
    <Stack>
      <Text>{`Count ${count}`}</Text>
      <Button label="Add" onPress={() => setCount(count + 1)} />
    </Stack>
  );
}

export default definePlugin({ expanded: Counter });
