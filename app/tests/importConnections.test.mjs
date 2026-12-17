// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy propozycji połączeń z importu (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { connectionsToOffer, sameHost } from "../src/lib/importConnections.ts";

test("same host ignores scheme, case and trailing slash", () => {
  assert.ok(sameHost("http://192.168.1.5:7125/", "192.168.1.5:7125"));
  assert.ok(sameHost("K1.local", "https://k1.local"));
  assert.ok(!sameHost("192.168.1.5", "192.168.1.6"));
});

test("connections already in My printers are not offered", () => {
  const hints = [
    { kind: "moonraker", host: "http://192.168.1.5:7125", name: "a" },
    { kind: "octoprint", host: "192.168.1.5", name: "b" },
    { kind: "prusalink", host: "10.0.0.2", name: "c" },
  ];
  const known = [{ kind: "moonraker", host: "192.168.1.5:7125" }, { kind: "prusalink", host: "10.0.0.3" }];
  assert.deepEqual(connectionsToOffer(hints, known).map((h) => h.name), ["b", "c"]);
});
