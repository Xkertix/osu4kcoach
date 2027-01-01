import assert from "node:assert/strict";
import { test } from "node:test";
import { compareSemver, evaluateWhatsNew } from "./changelog.ts";

test("compareSemver handles standard, prefixed, and multi-digit versions", () => {
  assert.equal(compareSemver("0.9.6", "0.9.7"), -1);
  assert.equal(compareSemver("0.9.7", "0.9.6"), 1);
  assert.equal(compareSemver("v0.9.7", "0.9.7"), 0);
  assert.equal(compareSemver("0.9.9", "0.9.10"), -1);
  assert.equal(compareSemver("0.9.99", "1.0.0"), -1);
  assert.equal(compareSemver("1.0", "1.0.0"), 0);
  assert.equal(compareSemver("bad", "0.9.7"), 0);
});

test("evaluateWhatsNew stays silent on fresh install and persists current version", () => {
  assert.deepEqual(evaluateWhatsNew("0.9.7", null), {
    shouldShow: false,
    persistVersion: "0.9.7",
  });
  assert.deepEqual(evaluateWhatsNew("0.9.7", "   "), {
    shouldShow: false,
    persistVersion: "0.9.7",
  });
});

test("evaluateWhatsNew shows modal only when stored version is older", () => {
  assert.deepEqual(evaluateWhatsNew("0.9.7", "0.9.6"), {
    shouldShow: true,
    persistVersion: null,
  });
  assert.deepEqual(evaluateWhatsNew("0.9.7", "v0.9.5"), {
    shouldShow: true,
    persistVersion: null,
  });
  assert.deepEqual(evaluateWhatsNew("0.9.7", "0.9.7"), {
    shouldShow: false,
    persistVersion: null,
  });
  assert.deepEqual(evaluateWhatsNew("0.9.7", "0.9.8"), {
    shouldShow: false,
    persistVersion: null,
  });
});
