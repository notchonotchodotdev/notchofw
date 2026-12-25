import { definePlugin, Stack, Text, t, usePreferences } from "@notcho/sdk";

function Translated() {
  const { layoutDirection } = usePreferences();
  return (
    <Stack>
      <Text value={t("greeting", { name: "Ada" })} />
      <Text value={`${t("files", { count: 3 })} ${layoutDirection}`} />
      <Text value={t("missing")} />
      <Text value={t("nowhere")} />
    </Stack>
  );
}

export default definePlugin({ expanded: Translated });
