import { Button, definePlugin, notch } from "@notcho/sdk";

function Alarm() {
  return <Button label="Ring" onPress={() => void notch.expand({ duration: 3000 })} />;
}

export default definePlugin({ expanded: Alarm });
