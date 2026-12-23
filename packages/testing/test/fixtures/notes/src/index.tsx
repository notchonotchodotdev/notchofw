import { Button, clipboard, definePlugin, persistedStore, Stack, Text, useStore } from "@notcho/sdk";

const count = persistedStore("count", 0);

function Notes() {
  const value = useStore(count);
  const copy = async () => {
    const pasted = await clipboard.readText();
    count.set(value + Number(pasted));
    await clipboard.writeText(`${value}`);
  };
  return (
    <Stack>
      <Text>{`Count ${value}`}</Text>
      <Button label="Copy" onPress={copy} />
    </Stack>
  );
}

export default definePlugin({ expanded: Notes });
