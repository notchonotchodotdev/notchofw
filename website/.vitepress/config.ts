import { defineConfig } from "vitepress";
import { adrs } from "./adrs.ts";

const repo = "https://github.com/notchonotchodotdev/notchofw";

const github = { theme: "alt", text: "View on GitHub", link: repo };

/** The landing page's frontmatter. It lives here because Biome's Markdown formatter doesn't keep YAML frontmatter. */
const home = {
  layout: "home",
  hero: {
    name: "Notcho",
    text: "Build native experiences for the MacBook notch, in TypeScript",
    tagline:
      "Small, live, glanceable apps that sit in the notch. You write the plugin in JSX; Notcho draws it with real native UI and runs it in a sandbox.",
    actions: [{ theme: "brand", text: "Read the specification", link: "/spec" }, github],
  },
  features: [
    {
      icon: "⚛️",
      title: "Plugins in TSX",
      details: "Describe your UI as a tree of components. No window code, no native APIs, no Xcode project.",
    },
    {
      icon: "🖥️",
      title: "Real native UI",
      details: "The host draws every component with native controls (SwiftUI on macOS), so plugins look consistent and animate smoothly.",
    },
    {
      icon: "🛡️",
      title: "Sandboxed by design",
      details: "Each plugin runs in its own QuickJS sandbox with CPU and memory limits and only the permissions it asks for.",
    },
    {
      icon: "🧪",
      title: "Built test-first",
      details: "100 % line and branch coverage, mutation testing at 90 % or more, and every linter on, enforced in CI.",
    },
  ],
};

export default defineConfig({
  title: "Notcho",
  description: "Build native experiences for the MacBook notch, in TypeScript.",
  base: "/notchofw/",
  cleanUrls: true,
  lastUpdated: false,
  // The ADR template links to a placeholder file name on purpose.
  ignoreDeadLinks: [/NNNN-title/],
  transformPageData(pageData) {
    if (pageData.relativePath === "index.md") Object.assign(pageData.frontmatter, home);
  },
  head: [["meta", { name: "theme-color", content: "#7c5cff" }]],
  themeConfig: {
    outline: [2, 3],
    nav: [
      { text: "Specification", link: "/spec" },
      { text: "Decisions", link: "/docs/adr/0001-record-architecture-decisions" },
      { text: "Contributing", link: `${repo}/blob/main/CONTRIBUTING.md` },
    ],
    sidebar: {
      "/spec": [{ text: "Design", items: [{ text: "Specification", link: "/spec" }] }],
      "/docs/": [
        { text: "Design", items: [{ text: "Specification", link: "/spec" }] },
        { text: "Architecture decisions", items: adrs().map(({ name, title }) => ({ text: title, link: `/docs/adr/${name}` })) },
      ],
    },
    socialLinks: [{ icon: "github", link: repo }],
    search: { provider: "local" },
    footer: { message: "Pre-alpha. Licensed under MIT or Apache-2.0.", copyright: "© Notcho contributors" },
  },
});
