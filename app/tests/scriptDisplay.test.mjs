// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy bezpiecznego pokazywania skryptów przetwarzania końcowego (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { MAX_LINE, MAX_LINES, displayLine, hiddenChars, scriptForDisplay } from "../src/lib/scriptDisplay.ts";

test("plain scripts are shown unchanged", () => {
  const s = 'python3 "/opt/my pp.py" --x 1\nC:\\Tools\\zażółć.exe';
  const d = scriptForDisplay(s);
  assert.equal(d.text, s);
  assert.equal(d.lines, 2);
  assert.equal(d.tooLong, false);
  assert.deepEqual(d.hidden, []);
});

test("bidi overrides, isolates and zero-width characters become visible escapes", () => {
  const s = "python3 safe.py \u{202E}exe.gpj\u{2066}x\u{2069}\u{200B}\u{200E}\u{200F}\u{61C}\u{FEFF}\u{200D}";
  const line = displayLine(s);
  for (const esc of ["\\u{202E}", "\\u{2066}", "\\u{2069}", "\\u{200B}", "\\u{200E}", "\\u{200F}", "\\u{61C}", "\\u{FEFF}", "\\u{200D}"]) {
    assert.ok(line.includes(esc), `${esc} missing in ${line}`);
  }
  assert.ok(!/[\u{202E}\u{2066}\u{2069}\u{200B}\u{200E}\u{200F}\u{61C}\u{FEFF}\u{200D}]/u.test(line));
  const d = scriptForDisplay(s);
  assert.deepEqual(d.hidden, ["U+202E", "U+2066", "U+2069", "U+200B", "U+200E", "U+200F", "U+061C", "U+FEFF", "U+200D"]);
});

test("control characters, tabs and unusual spaces are escaped", () => {
  assert.equal(displayLine("a\u0007b\tc\u{A0}d\u001B[2Je"), "a\\u{7}b\\tc\\u{A0}d\\u{1B}[2Je");
  assert.deepEqual(hiddenChars("a\u0007b\tc"), ["U+0007"]);
  // Tabulator i końce wierszy (także \r\n) nie blokują zatwierdzenia.
  assert.deepEqual(hiddenChars("a\tb\r\nc"), []);
  assert.deepEqual(hiddenChars("a\rb"), ["U+000D"]);
});

test("long runs of spaces are collapsed into a marker", () => {
  assert.equal(displayLine("a   b"), "a   b");
  assert.equal(displayLine(`safe.sh${" ".repeat(150)}; rm -rf ~`), "safe.sh␣×150; rm -rf ~");
});

test("long lines are cut with the number of hidden characters", () => {
  const line = displayLine("x".repeat(MAX_LINE + 57));
  assert.equal(line, `${"x".repeat(MAX_LINE)}… (+57 chars)`);
  // Spacje liczą się do limitu – ukrycie polecenia za spacjami nie pomaga.
  assert.equal(displayLine(`a${" ".repeat(MAX_LINE + 10)}evil`), `a␣×${MAX_LINE + 10}… (+4 chars)`);
});

test("too many lines cannot be confirmed in the dialog", () => {
  const ok = scriptForDisplay(Array.from({ length: MAX_LINES }, (_, i) => `s${i}.sh`).join("\n"));
  assert.equal(ok.tooLong, false);
  const long = scriptForDisplay(Array.from({ length: MAX_LINES + 1 }, (_, i) => `s${i}.sh`).join("\n"));
  assert.equal(long.tooLong, true);
  assert.equal(long.lines, MAX_LINES + 1);
  assert.equal(long.text.split("\n").length, MAX_LINES);
});
