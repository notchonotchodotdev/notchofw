import { definePlugin, Text, useDisplay, useEffect, useState } from "@notcho/sdk";

function Ticker() {
  const [seconds, setSeconds] = useState(0);
  const display = useDisplay();
  useEffect(() => {
    const timer = setInterval(() => setSeconds((s) => s + 1), 1000);
    return () => clearInterval(timer);
  }, []);
  return <Text>{`${seconds} s on ${display.width} pt`}</Text>;
}

export default definePlugin({ expanded: Ticker });
