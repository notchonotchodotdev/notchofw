/// <reference types="vitepress/client" />
import type { Theme } from "vitepress";
import DefaultTheme from "vitepress/theme";
import NotchDemo from "./NotchDemo.ts";
import "./style.css";

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component("NotchDemo", NotchDemo);
  },
} satisfies Theme;
