// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy zapisu drzew malowania (stany kolorów) i wypełniania powierzchni (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { encodeTree, parseTree, smartFill, triangleNeighbors } from "../src/lib/paint.ts";

test("colour states use the extended TriangleSelector encoding", () => {
  // Jak w PrusaSlicerze / Orca: 0b1100, potem stan − 3 (3..17) albo 0b1111 i stan − 18.
  assert.equal(encodeTree(3), "0C");
  assert.equal(encodeTree(4), "1C");
  assert.equal(encodeTree(18), "0FC");
  assert.equal(encodeTree(2), "8");
  for (const s of [0, 1, 2, 3, 7, 17, 18, 30]) assert.equal(parseTree(encodeTree(s), true), s);
  // Bez `extended` (szew, podpory) stany kolorów to brak malowania.
  assert.equal(parseTree("1C"), 0);
  const split = { sides: 3, special: 0, c: [4, 0, 1, 20] };
  assert.deepEqual(parseTree(encodeTree(split), true), split);
  // Ucięty stan rozszerzony – uszkodzony tekst.
  assert.equal(parseTree("FC", true), null);
});

test("colour states above 32 use a run of 0b1111 nibbles (Bambu Studio)", () => {
  // stan − 3 = 15·k + reszta: k półbajtów F, potem reszta.
  assert.equal(encodeTree(17), "EC");
  assert.equal(encodeTree(32), "EFC");
  assert.equal(encodeTree(33), "0FFC");
  assert.equal(encodeTree(47), "EFFC");
  assert.equal(encodeTree(48), "0FFFC");
  for (const s of [17, 18, 32, 33, 47, 48, 64, 96]) assert.equal(parseTree(encodeTree(s), true), s, String(s));
  assert.equal(parseTree("0FFFC", true), 48);
  // Ciąg F bez zakończenia albo stan powyżej 255 – uszkodzony.
  assert.equal(parseTree("FFC", true), null);
  assert.equal(parseTree("0" + "F".repeat(20) + "C", true), null);
});

test("smart fill stops at sharp edges", () => {
  // Dwa trójkąty płaskiego kwadratu (z = 0) i jeden pionowy przy krawędzi x = 1.
  const tris = [
    [0, 0, 0, 1, 0, 0, 1, 1, 0],
    [0, 0, 0, 1, 1, 0, 0, 1, 0],
    [1, 0, 0, 1, 0, 1, 1, 1, 0],
  ];
  const p = new Float32Array(tris.flat());
  const nb = triangleNeighbors(p);
  assert.deepEqual([...nb.slice(0, 3)].filter((x) => x >= 0).sort(), [1, 2]);
  assert.deepEqual(smartFill(p, nb, 0, 30).sort(), [0, 1]);
  assert.deepEqual(smartFill(p, nb, 0, 95).sort(), [0, 1, 2]);
  assert.deepEqual(smartFill(p, nb, 2, 30), [2]);
});

test("neighbours weld vertices and skip non-manifold edges", () => {
  // Trzy trójkąty na wspólnej krawędzi (0,0,0)–(1,0,0) i czwarty dołączony do pierwszego.
  const tris = [
    [0, 0, 0, 1, 0, 0, 0, 1, 0],
    [1, 0, 0, 0, 0, 0, 0, -1, 0],
    [0, 0, 0, 1, 0, 0, 0, 0, 1],
    [1, 0, 0, 1, 1, 0, 0, 1, 0],
  ];
  const nb = triangleNeighbors(new Float32Array(tris.flat()));
  // Krawędź niemanifoldowa nie łączy nikogo; krawędź (1,0,0)–(0,1,0) łączy 0 i 3.
  assert.deepEqual([...nb.slice(0, 3)], [-1, 3, -1]);
  assert.deepEqual([...nb.slice(3, 6)], [-1, -1, -1]);
  assert.deepEqual([...nb.slice(6, 9)], [-1, -1, -1]);
  assert.equal([...nb.slice(9, 12)].filter((x) => x === 0).length, 1);
});
