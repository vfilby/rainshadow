import { describe, expect, it } from "vitest";
import {
  applySettings,
  clampNickWidth,
  clampPanelWidth,
  customFontValue,
  NICK_WIDTH_MAX,
  NICK_WIDTH_MIN,
  nickWidthAfterDrag,
  panelWidthAfterDrag,
  UI_SCALE,
  zoomStep,
} from "./settings";
import { DEFAULT_SETTINGS } from "../api/mock";

describe("text size", () => {
  it("steps to the next multiple of 10 within 80–200 and resets to 100", () => {
    expect(zoomStep(100, 1)).toBe(110);
    expect(zoomStep(100, -1)).toBe(90);
    expect(zoomStep(95, 1)).toBe(100);
    expect(zoomStep(95, -1)).toBe(90);
    expect(zoomStep(200, 1)).toBe(UI_SCALE.max);
    expect(zoomStep(80, -1)).toBe(UI_SCALE.min);
    expect(zoomStep(150, 0)).toBe(UI_SCALE.def);
    expect(zoomStep(NaN, 1)).toBe(110);
  });
});

describe("custom font", () => {
  it("quotes the family name and drops what can't be in one", () => {
    expect(customFontValue("Iosevka Aile")).toBe('"Iosevka Aile"');
    expect(customFontValue("  Fira_Code-2.0  ")).toBe('"Fira_Code-2.0"');
    expect(customFontValue('"x"; } body { color: red')).toBe('"x body color red"');
    expect(customFontValue("源ノ角ゴシック")).toBe('"源ノ角ゴシック"');
    expect(customFontValue("")).toBeNull();
    expect(customFontValue('";')).toBeNull();
  });
});

describe("applySettings", () => {
  /** A root element without a DOM: the attributes and inline properties the function sets. */
  function fakeRoot(classes: string[] = []) {
    const props = new Map<string, string>();
    return {
      props,
      dataset: {} as Record<string, string | undefined>,
      classList: { contains: (c: string) => classes.includes(c) },
      style: {
        setProperty: (k: string, v: string) => void props.set(k, v),
        removeProperty: (k: string) => void props.delete(k),
      },
    } as unknown as HTMLElement & { props: Map<string, string> };
  }

  it("puts the message face, its size and a custom family on the root", () => {
    const root = fakeRoot();
    applySettings({ ...DEFAULT_SETTINGS, message_font: "custom", custom_font: "Iosevka", font_size: 15 }, root);
    expect(root.dataset.font).toBe("custom");
    expect(root.props.get("--font-custom")).toBe('"Iosevka"');
    expect(root.props.get("--msg-size")).toBe("15px");
    applySettings({ ...DEFAULT_SETTINGS, message_font: "serif", custom_font: "Iosevka" }, root);
    expect(root.dataset.font).toBe("serif");
    expect(root.props.has("--font-custom")).toBe(false);
  });

  it("zooms the root in a browser only; in the app the native side zooms the webview", () => {
    const browser = fakeRoot();
    applySettings({ ...DEFAULT_SETTINGS, ui_scale: 125 }, browser);
    expect(browser.props.get("zoom")).toBe("1.25");
    applySettings({ ...DEFAULT_SETTINGS, ui_scale: 100 }, browser);
    expect(browser.props.has("zoom")).toBe(false);
    const app = fakeRoot(["tauri", "mac"]);
    applySettings({ ...DEFAULT_SETTINGS, ui_scale: 125 }, app);
    expect(app.props.has("zoom")).toBe(false);
  });
});

describe("nick column grip", () => {
  it("drags in whole characters, clamped to the backend's range", () => {
    expect(nickWidthAfterDrag(10, 0, 8)).toBe(10);
    expect(nickWidthAfterDrag(10, 16, 8)).toBe(12);
    expect(nickWidthAfterDrag(10, 3, 8)).toBe(10); // less than half a character: stays
    expect(nickWidthAfterDrag(10, 5, 8)).toBe(11); // more than half: rounds up
    expect(nickWidthAfterDrag(10, -40, 8)).toBe(NICK_WIDTH_MIN);
    expect(nickWidthAfterDrag(10, 4000, 8)).toBe(NICK_WIDTH_MAX);
  });

  it("ignores a bad character width instead of producing NaN", () => {
    expect(nickWidthAfterDrag(12, 40, 0)).toBe(12);
    expect(nickWidthAfterDrag(12, 40, NaN)).toBe(12);
    expect(clampNickWidth(99)).toBe(NICK_WIDTH_MAX);
    expect(clampNickWidth(1)).toBe(NICK_WIDTH_MIN);
  });
});

describe("panel dividers", () => {
  it("drags the sidebar rightwards to widen it, the thread column leftwards", () => {
    expect(panelWidthAfterDrag("sidebar_width", 248, 40, 1)).toBe(288);
    expect(panelWidthAfterDrag("sidebar_width", 248, -40, 1)).toBe(208);
    expect(panelWidthAfterDrag("thread_width", 468, -40, -1)).toBe(508);
    expect(panelWidthAfterDrag("thread_width", 468, 40, -1)).toBe(428);
    expect(panelWidthAfterDrag("sidebar_width", 248, 0.4, 1)).toBe(248);
  });

  it("stays within the backend's range and the room the conversation leaves", () => {
    expect(panelWidthAfterDrag("sidebar_width", 248, -900, 1)).toBe(180);
    expect(panelWidthAfterDrag("sidebar_width", 248, 900, 1)).toBe(480);
    expect(panelWidthAfterDrag("thread_width", 468, -9000, -1)).toBe(900);
    expect(panelWidthAfterDrag("sidebar_width", 248, 900, 1, 300)).toBe(300);
    // a tiny window: the minimum still wins over the room
    expect(clampPanelWidth("sidebar_width", 248, 100)).toBe(180);
    expect(clampPanelWidth("thread_width", 99999)).toBe(900);
  });
});
