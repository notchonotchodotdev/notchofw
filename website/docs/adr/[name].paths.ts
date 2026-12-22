import { adrs } from "../../.vitepress/adrs.ts";

export default {
  paths: () => adrs().map(({ name, content }) => ({ params: { name }, content })),
};
