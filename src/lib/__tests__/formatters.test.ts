import { describe, expect, it } from "vitest";
import type { FrontmostApp, SessionSummary } from "../../types/domain";
import { appMatchesHarness, resolveDispatchTarget } from "../formatters";

const ghostty: FrontmostApp = {
  bundle_id: "com.mitchellh.ghostty",
  pid: 501,
  name: "Ghostty",
};

const antigravityApp: FrontmostApp = {
  bundle_id: "com.google.antigravity",
  pid: 502,
  name: "Antigravity",
};

const chrome: FrontmostApp = {
  bundle_id: "com.google.Chrome",
  pid: 503,
  name: "Google Chrome",
};

const agySession = { harness: "antigravity" } as SessionSummary;

describe("Antigravity CLI host matching", () => {
  it("treats terminal apps as valid hosts for Antigravity sessions", () => {
    expect(appMatchesHarness(ghostty, "antigravity")).toBe(true);
    expect(appMatchesHarness(antigravityApp, "antigravity")).toBe(true);
    expect(appMatchesHarness(chrome, "antigravity")).toBe(false);
  });

  it("routes Antigravity feedback to the terminal when summoned from Ghostty", () => {
    const target = resolveDispatchTarget(agySession, {
      summoned_app: ghostty,
      summoned_session_id: "conv-1",
      summoned_session: null,
      session_match_exact: true,
      accessibility_trusted: true,
    });
    expect(target.targetAppName).toBe("Ghostty");
    expect(target.matchesSummonedHarness).toBe(true);
  });
});
