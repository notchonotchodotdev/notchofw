import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitepress";
import { adrs } from "./adrs.ts";

/**
 * Where the site serves the manifest JSON Schema: the path of the `$schema` URL manifests carry
 * (`https://notchonotcho.dev/schema/manifest-v1.json`), and under the GitHub Pages base until that domain (NOT-384) is set.
 */
export const MANIFEST_SCHEMA_PATH = "schema/manifest-v1.json";
const manifestSchema = fileURLToPath(new URL("../../crates/notcho-protocol/generated/schema/manifest.schema.json", import.meta.url));

const repo = "https://github.com/notchonotchodotdev/notchofw";
/** The site's address once the custom domain (NOT-384) is set: manifests' `$schema` and the scaffold's AGENTS.md name it. */
export const SITE_URL = "https://notchonotcho.dev";
const docs = fileURLToPath(new URL("../../docs/", import.meta.url));

/** The plugin author guides in docs/, each included by a page under website/docs/. */
export const GUIDES = [
  { text: "Getting started", link: "/docs/getting-started" },
  { text: "SDK", link: "/docs/sdk" },
  { text: "Components", link: "/docs/components" },
  { text: "UI kit", link: "/docs/ui" },
  { text: "Write a component", link: "/docs/write-a-component" },
  { text: "Presentation", link: "/docs/presentation" },
  { text: "Testing plugins", link: "/docs/testing" },
  { text: "Environments and flavors", link: "/docs/environments" },
  { text: "Run the app", link: "/docs/developing" },
  { text: "Manifest", link: "/docs/manifest" },
  { text: "Permissions", link: "/docs/permissions" },
  { text: "Publishing", link: "/docs/publishing" },
  { text: "Standalone apps", link: "/docs/standalone" },
  { text: "Architecture", link: "/docs/architecture" },
];

const tagline = "Little apps for the top of your screen.";
const description =
  "Little apps for the top of your screen, built in TypeScript: notcho runs them sandboxed and draws them natively, in a real or faux notch. macOS first; Windows and Linux follow.";

/** llms.txt (llmstxt.org) and llms-full.txt, every guide in one file, so a coding agent loads the docs in one fetch. */
function writeLlmsTxt(outDir: string) {
  const markdown = GUIDES.map(({ link }) => readFileSync(`${docs}${link.slice("/docs/".length)}.md`, "utf8"));
  const links = GUIDES.map(({ text, link }) => `- [${text}](${SITE_URL}${link})`);
  const index = [
    "# notcho",
    "",
    `> ${description}`,
    "",
    `All of them in one file: ${SITE_URL}/llms-full.txt`,
    "",
    "## Guides",
    "",
    ...links,
  ];
  writeFileSync(join(outDir, "llms.txt"), `${index.join("\n")}\n`);
  writeFileSync(join(outDir, "llms-full.txt"), markdown.join("\n"));
}
/** Absolute, as Open Graph needs; the GitHub Pages address until the custom domain (NOT-384) is set. */
const socialPreview = "https://notchonotchodotdev.github.io/notchofw/social-preview.png";

const github = { theme: "alt", text: "View on GitHub", link: repo };

/** The landing page's frontmatter. It lives here because Biome's Markdown formatter doesn't keep YAML frontmatter. */
const home = {
  layout: "home",
  hero: {
    name: "notcho",
    text: "Little apps for the top of your screen",
    tagline:
      "notcho runs them sandboxed and draws them natively: in the notch where the screen has one, in a faux notch at the top centre everywhere else. You write the plugin in JSX once. 1.0 ships the macOS app; the Windows and Linux hosts follow.",
    actions: [
      { theme: "brand", text: "Try the demo", link: "#try-it" },
      { theme: "alt", text: "Read the specification", link: "/spec" },
      github,
    ],
  },
  features: [
    {
      icon: "🖥️",
      title: "Every screen",
      details:
        "No notch? No problem. Mac displays without one get a faux notch from 1.0; Windows and Linux get the same island in 1.1 and 1.2.",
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
  title: "notcho",
  description,
  base: "/notchofw/",
  cleanUrls: true,
  lastUpdated: false,
  // The ADR template links to a placeholder file name on purpose.
  ignoreDeadLinks: [/NNNN-title/],
  buildEnd({ outDir }) {
    const target = join(outDir, MANIFEST_SCHEMA_PATH);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(manifestSchema, target);
    writeLlmsTxt(outDir);
  },
  transformPageData(pageData) {
    if (pageData.relativePath === "index.md") Object.assign(pageData.frontmatter, home);
  },
  // The brand kit (assets/brand) is the site's public folder: favicon, apple-touch-icon and social preview.
  vite: {
    publicDir: "../assets/brand",
    // The guides are rendered as website/docs/*.md, so their images in the repository (docs/components.md's Mac snapshots)
    // resolve from the repository's root, as on GitHub.
    resolve: { alias: [{ find: /^\.\.\/hosts\//, replacement: fileURLToPath(new URL("../../hosts/", import.meta.url)) }] },
  },
  head: [
    ["meta", { name: "theme-color", content: "#7c5cff" }],
    ["link", { rel: "icon", type: "image/svg+xml", href: "/notchofw/favicon.svg" }],
    ["link", { rel: "icon", href: "/notchofw/favicon.ico", sizes: "32x32" }],
    ["link", { rel: "apple-touch-icon", href: "/notchofw/mark-180.png" }],
    ["meta", { property: "og:type", content: "website" }],
    ["meta", { property: "og:title", content: "notcho" }],
    ["meta", { property: "og:description", content: tagline }],
    ["meta", { property: "og:image", content: socialPreview }],
    ["meta", { property: "og:image:width", content: "1280" }],
    ["meta", { property: "og:image:height", content: "640" }],
    ["meta", { name: "twitter:card", content: "summary_large_image" }],
    ["meta", { name: "twitter:title", content: "notcho" }],
    ["meta", { name: "twitter:description", content: tagline }],
    ["meta", { name: "twitter:image", content: socialPreview }],
  ],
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
        { text: "Guides", items: GUIDES },
        { text: "Design", items: [{ text: "Specification", link: "/spec" }] },
        { text: "Architecture decisions", items: adrs().map(({ name, title }) => ({ text: title, link: `/docs/adr/${name}` })) },
      ],
    },
    socialLinks: [{ icon: "github", link: repo }],
    search: { provider: "local" },
    footer: { message: "Pre-alpha. Licensed under MIT or Apache-2.0.", copyright: "© notcho contributors" },
  },
});
