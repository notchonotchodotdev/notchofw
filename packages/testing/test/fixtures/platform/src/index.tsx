import { definePlugin, Text, usePlatform } from "@notcho/sdk";

function Platform() {
  const { platform, environment, isMacOS, isTest } = usePlatform();
  return <Text>{`${platform} ${environment} macOS ${isMacOS} test ${isTest}`}</Text>;
}

export default definePlugin({ expanded: Platform });
