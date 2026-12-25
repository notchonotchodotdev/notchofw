// Written by tests/end_to_end.rs; don't edit. `bun run check` type-checks it.
import type { RenderFrame, StateFrame } from "../../../notcho-protocol/generated/ts/protocol.ts";

export const state: StateFrame = {
  "animation": {
    "type": "none"
  },
  "appearance": {},
  "display": "37D8832A-2D66-02CA-B9F7-8F30A301B230",
  "frame": {
    "height": 32.0,
    "width": 206.0,
    "x": 653.0,
    "y": 0.0
  },
  "seq": 1,
  "state": {
    "type": "idle"
  },
  "visible": {
    "compact": null,
    "page": null,
    "pages": []
  }
};

export const render: RenderFrame = {
  "plugin": "com.example.counter",
  "revision": 2,
  "seq": 4,
  "slots": {
    "expanded": {
      "children": [
        {
          "props": {
            "accessibilityHidden": false,
            "style": "body",
            "tabularDigits": false,
            "value": "2 clicks",
            "weight": "regular"
          },
          "type": "Text"
        },
        {
          "handlers": {
            "onPress": "h1"
          },
          "props": {
            "accessibilityHidden": false,
            "label": "Count",
            "variant": "secondary"
          },
          "type": "Button"
        }
      ],
      "props": {
        "accessibilityHidden": false,
        "align": "start",
        "direction": "column",
        "justify": "start",
        "spacing": 0.0
      },
      "type": "Stack"
    }
  }
};
