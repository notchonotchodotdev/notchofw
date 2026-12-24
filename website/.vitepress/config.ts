import { defineConfig } from "vitepress";
import { adrs } from "./adrs.ts";

const repo = "https://github.com/notchonotchodotdev/notchofw";

/** The plugin author guides in docs/, each included by a page under website/docs/. */
const guides = [
  { text: "Getting started", link: "/docs/getting-started" },
  { text: "SDK", link: "/docs/sdk" },
  { text: "Components", link: "/docs/components" },
  { text: "Manifest", link: "/docs/manifest" },
  { text: "Permissions", link: "/docs/permissions" },
];

const github = { theme: "alt", text: "View on GitHub", link: repo };

/** The landing page's frontmatter. It lives here because Biome's Markdown formatter doesn't keep YAML frontmatter. */
const home = {
  layout: "home",
  hero: {
    name: "Notcho",
    text: "A notch for every screen. Build live apps for it in TypeScript",
    tagline:
      "On a MacBook with a notch, Notcho lives in the notch. On older MacBooks, external monitors, Windows and Linux, it draws a faux notch at the top of the screen. You write the plugin in JSX once; it runs on all of them.",
    actions: [
      { theme: "brand", text: "Try the demo", link: "#try-it" },
      { theme: "alt", text: "Read the specification", link: "/spec" },
      github,
    ],
  },
  features: [
    {
      icon: "🖥️",
      title: "Not just MacBooks",
      details:
        "No notch? No problem. Older MacBooks and external displays get a faux notch from 1.0; Windows and Linux get the same island in 1.1 and 1.2.",
    },
    {
      icon: "⚛️",
      title: "TSX in, native UI out",
      details:
        "Describe your UI as a tree of components. The host draws it with native controls, so there's no window code, no native API and no Xcode project.",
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
  description: "A notch for every screen: live, glanceable apps in a real or faux notch on macOS, Windows and Linux, built in TypeScript.",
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
      { text: "Guides", link: "/docs/getting-started" },
      { text: "Specification", link: "/spec" },
      { text: "Decisions", link: "/docs/adr/0001-record-architecture-decisions" },
      { text: "Contributing", link: `${repo}/blob/main/CONTRIBUTING.md` },
    ],
    sidebar: {
      "/spec": [{ text: "Design", items: [{ text: "Specification", link: "/spec" }] }],
      "/docs/": [
        { text: "Guides", items: guides },
        { text: "Design", items: [{ text: "Specification", link: "/spec" }] },
        { text: "Architecture decisions", items: adrs().map(({ name, title }) => ({ text: title, link: `/docs/adr/${name}` })) },
      ],
    },
    socialLinks: [{ icon: "github", link: repo }],
    search: { provider: "local" },
    footer: { message: "Pre-alpha. Licensed under MIT or Apache-2.0.", copyright: "© Notcho contributors" },
  },
});
