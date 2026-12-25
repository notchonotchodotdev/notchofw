import { definePlugin, Text, useEffect, usePreferences, useState } from "@notcho/sdk";

function Preferences() {
  const [mounts, setMounts] = useState(0);
  useEffect(() => setMounts((n) => n + 1), []);
  const { languages, layoutDirection, colorScheme, reduceMotion, increaseContrast } = usePreferences();
  return <Text>{`${languages.join(",")} ${layoutDirection} ${colorScheme} ${reduceMotion} ${increaseContrast} mounted ${mounts}`}</Text>;
}

export default definePlugin({ expanded: Preferences });
