// The model's rules (contract/SPEC.md, "The model") beyond what the golden fixtures show.
import { describe, expect, it } from "vitest";
import { buildModel, humanize, parseShot, slugify } from "../src/render-entry.js";

describe("parseShot", () => {
  it.each([
    ["overview-dark-1440", 1440, 900, { key: "overview", theme: "dark", size: "desktop", x2: false, cssWidth: 1440 }],
    ["overview-light-390", 390, 844, { key: "overview", theme: "light", size: "phone", x2: false, cssWidth: 390 }],
    ["ios/usage-light.png", 1206, 2622, { key: "ios/usage", theme: "light", size: "phone", x2: false, cssWidth: null }],
    ["mac/setup-dark", 840, 420, { key: "mac/setup", theme: "dark", size: "desktop", x2: false, cssWidth: null }],
    ["shots/app/billing/1440-dark-2x", 2880, 1800, { key: "shots/app/billing", theme: "dark", size: "desktop", x2: true, cssWidth: 1440 }],
    ["home-light-767", 767, 900, { key: "home", theme: "light", size: "phone", x2: false, cssWidth: 767 }],
    ["home-light-768", 768, 900, { key: "home", theme: "light", size: "desktop", x2: false, cssWidth: 768 }],
    ["dark-mode-light", 1440, 900, { key: "dark-mode", theme: "light", size: "desktop", x2: false, cssWidth: null }],
    // A width and theme with no folder isn't a screen of its own: it pairs as `<screen>-<theme>`.
    ["1440-dark", 1440, 900, { key: "1440", theme: "dark", size: "desktop", x2: false, cssWidth: null }],
    ["x/\u0661\u0664\u0664\u0660-light", 1440, 900, { key: "x/\u0661\u0664\u0664\u0660", theme: "light", size: "desktop", x2: false, cssWidth: null }],
    ["a-light-1440\n", 1440, 900, { key: "a-light-1440\n", theme: null, size: "desktop", x2: false, cssWidth: null }],
    ["logo.PNG", 1200, 630, { key: "logo", theme: null, size: "desktop", x2: false, cssWidth: null }],
  ] as const)("%s", (name, w, h, shot) => {
    expect(parseShot(name, w, h)).toEqual(shot);
  });
});

it("humanize and slugify", () => {
  expect(humanize(["billing", "free_plan"])).toBe("Billing, free plan");
  expect(humanize(["--x--"])).toBe("X");
  expect(humanize(["ßig"])).toBe("SSig");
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
    expect(buildModel({ groups: [{ name: "G", items: [first, second] }] }).groups[0].screens[0].variants[0].url).toBe(first.url);
  });

  it("drops a screen with only a 2x copy, and fails when nothing is left", () => {
    expect(() => buildModel({ groups: [{ name: "G", items: [item("a/1440-light-2x")] }] })).toThrow(/no screenshots/);
  });

  it("refuses a screen with one theme at a size, never showing it in the other", () => {
    const groups = [{ name: "G", items: [item("a-light-1440"), item("a-dark-1440"), item("a-light-390", 390, 844)] }];
    expect(() => buildModel({ groups })).toThrow("gallery screen a in group G has a light phone screenshot but no dark one");
  });

  it("clamps the heading level", () => {
    const groups = [{ name: "G", items: [item("a")] }];
    expect(buildModel({ groups }, { headingLevel: 9 }).headingLevel).toBe(4);
    expect(buildModel({ groups }, { headingLevel: 0 }).headingLevel).toBe(1);
    expect(() => buildModel({ groups }, { headingLevel: 2.7 })).toThrow(/headingLevel/);
  });
});
