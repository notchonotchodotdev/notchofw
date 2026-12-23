import { Button, definePlugin, Stack, Text, useState } from "@notcho/sdk";

function Weather() {
  const [shown, setShown] = useState("Nothing yet");
  const show = (url: string) => async () => {
    try {
      const response = await fetch(url);
      setShown(`${response.status} ${await response.text()}`);
    } catch (error) {
      setShown((error as Error).name);
    }
  };
  return (
    <Stack>
      <Text>{shown}</Text>
      <Button label="Today" onPress={show("https://api.example.com/today")} />
      <Button label="Elsewhere" onPress={show("https://elsewhere.example.org/today")} />
    </Stack>
  );
}

export default definePlugin({ expanded: Weather });
