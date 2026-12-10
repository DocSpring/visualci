// The model's rules (contract/SPEC.md, "The model") beyond what the golden fixtures show.
import { describe, expect, it } from "vitest";
import { buildModel, humanize, parseShot, slugify } from "../src/render-entry.js";

describe("parseShot", () => {
  it.each([
    ["overview-dark-1440", { key: "overview", values: { theme: "dark" }, x2: false, cssWidth: 1440 }],
    ["ios/usage-light.png", { key: "ios/usage", values: { theme: "light" }, x2: false, cssWidth: null }],
    [
      "shots/app/billing/1440-dark-2x",
      { key: "shots/app/billing", values: { theme: "dark" }, x2: true, cssWidth: 1440 },
    ],
    ["dark-mode-light", { key: "dark-mode", values: { theme: "light" }, x2: false, cssWidth: null }],
    // Values and the width in any order, and a size by name.
    ["home-1440-light", { key: "home", values: { theme: "light" }, x2: false, cssWidth: 1440 }],
    ["home-phone-dark", { key: "home", values: { theme: "dark", size: "phone" }, x2: false, cssWidth: null }],
    [
      "shots/home/phone-light",
      { key: "shots/home", values: { theme: "light", size: "phone" }, x2: false, cssWidth: null },
    ],
    // `<screen>/<width>`: a theme-less app's sizes pair by folder.
    ["issues/1440", { key: "issues", values: {}, x2: false, cssWidth: 1440 }],
    ["issues/390-2x", { key: "issues", values: {}, x2: true, cssWidth: 390 }],
    // A width alone after other words, or a name that is only values, is a screen of its own.
    ["overview-1440", { key: "overview-1440", values: {}, x2: false, cssWidth: null }],
    ["light", { key: "light", values: {}, x2: false, cssWidth: null }],
    ["1440-dark", { key: "1440-dark", values: {}, x2: false, cssWidth: null }],
    ["a-1440-2x", { key: "a-1440-2x", values: {}, x2: false, cssWidth: null }],
    [
      "x/\u0661\u0664\u0664\u0660-light",
      { key: "x/\u0661\u0664\u0664\u0660", values: { theme: "light" }, x2: false, cssWidth: null },
    ],
    ["a-light-1440\n", { key: "a-light-1440\n", values: {}, x2: false, cssWidth: null }],
    ["logo.PNG", { key: "logo", values: {}, x2: false, cssWidth: null }],
  ] as const)("%s", (name, shot) => {
    expect(parseShot(name)).toEqual(shot);
  });

  it("takes a dimension keyed like an Object.prototype member", () => {
    const dims = buildModel(
      { groups: [{ name: "G", items: [{ name: "a", url: "https://x/a", width: 1, height: 1 }] }] },
      { dimensions: [{ key: "constructor", values: [{ key: "one" }, { key: "two" }] }] },
    ).dimensions;
    expect(parseShot("a-two", dims)).toEqual({ key: "a", values: { constructor: "two" }, x2: false, cssWidth: null });
  });

  it("peels the longest value key, a dimension at most once", () => {
    const dims = buildModel(
      { groups: [{ name: "G", items: [{ name: "a", url: "https://x/a", width: 1, height: 1 }] }] },
      {
        dimensions: [
          { key: "theme", values: [{ key: "light" }, { key: "dark" }, { key: "high-contrast" }] },
          { key: "lang", values: [{ key: "en" }, { key: "fr" }] },
        ],
      },
    ).dimensions;
    expect(parseShot("pricing-high-contrast-fr", dims)).toEqual({
      key: "pricing",
      values: { theme: "high-contrast", lang: "fr" },
      x2: false,
      cssWidth: null,
    });
    expect(parseShot("dark-light", dims)).toEqual({
      key: "dark",
      values: { theme: "light" },
      x2: false,
      cssWidth: null,
    });
  });
});

it("humanize and slugify", () => {
  expect(humanize(["billing", "free_plan"])).toBe("Billing, free plan");
  expect(humanize(["--x--"])).toBe("X");
  expect(humanize(["ßig"])).toBe("SSig");
  expect(humanize(["newSession"])).toBe("New session");
  expect(humanize(["APIKeys"])).toBe("API keys");
  expect(humanize(["iOSSettings"])).toBe("iOS settings");
  expect(humanize(["Settings", "Profile"])).toBe("Settings, profile");
  expect(humanize(["iPhone-home"])).toBe("iPhone home");
  expect(slugify("Mac approver")).toBe("mac-approver");
  expect(slugify("İOS")).toBe("os");
  expect(slugify("---")).toBe("group");
});

const item = (name: string, width = 1440, height = 900) => ({ name, url: `https://x/${name}.png`, width, height });

describe("buildModel", () => {
  it("sorts by code point, not UTF-16 unit", () => {
    const m = buildModel({ groups: [{ name: "G", items: [item("\u{1F600}"), item("～")] }] });
    expect(m.groups[0].screens.map((s) => s.key)).toEqual(["～", "\u{1F600}"]);
  });

  it("keeps the first image for a variant, so a second platform's is ignored", () => {
    const first = item("a");
    const second = { ...item("a"), url: "https://x/a@webkit.png" };
    expect(buildModel({ groups: [{ name: "G", items: [first, second] }] }).groups[0].screens[0].variants[0].url).toBe(
      first.url,
    );
  });

  it("drops a screen with only a 2x copy, and fails when nothing is left", () => {
    expect(() => buildModel({ groups: [{ name: "G", items: [item("a/1440-light-2x")] }] })).toThrow(/no screenshots/);
  });

  it("refuses a screen with one theme at a size, never showing it in the other", () => {
    const groups = [{ name: "G", items: [item("a-light-1440"), item("a-dark-1440"), item("a-light-390", 390, 844)] }];
    expect(() => buildModel({ groups })).toThrow("gallery screen a in group G has no dark phone screenshot");
  });

  it("clamps the heading level", () => {
    const groups = [{ name: "G", items: [item("a")] }];
    expect(buildModel({ groups }, { headingLevel: 9 }).headingLevel).toBe(4);
    expect(buildModel({ groups }, { headingLevel: 0 }).headingLevel).toBe(1);
    expect(() => buildModel({ groups }, { headingLevel: 2.7 })).toThrow(/headingLevel/);
  });
});
