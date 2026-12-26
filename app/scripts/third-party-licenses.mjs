// SPDX-License-Identifier: AGPL-3.0-or-later
// Generates THIRD-PARTY-LICENSES.md (repository root): the full license texts of the third-party
// code shipped in Plyline Slicer, grouped by identical text, with every package and version that
// uses each text.
//
//  node scripts/third-party-licenses.mjs          – regenerates the file (`npm run licenses`)
//  node scripts/third-party-licenses.mjs --check  – only checks that every shipped Rust crate and
//                                                   npm package (name + version) is listed;
//                                                   exit code 1 otherwise (`npm run licenses:check`)
//
// Rust: `cargo about generate --format json` (configuration in about.toml: accepted licenses,
// target platforms, no build/dev dependencies) for the license texts; the crate list itself is
// `cargo tree -e normal` for the same targets (the workspace = the app and plyline-cli). Crates
// that cargo-about misses (it skips some target-specific renamed dependencies) are read from the
// crate's own LICENSE*/COPYING* files in the cargo registry.
// npm: the packages that end up in the frontend bundle – the `dependencies` of app/package.json
// (with their dependencies) plus svelte and @sveltejs/kit, which are devDependencies but whose
// client runtime is compiled into the bundle; of their own dependencies only the ones the client
// runtime imports are included (the rest is the compiler / dev server). Checked against the
// sources listed in the source maps of `vite build --sourcemap`. Texts come from the
// LICENSE*/COPYING*/NOTICE* files in node_modules/<package>.
// Requirements: cargo-about (`cargo install cargo-about --locked --features cli`), `npm ci`.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const app = join(root, "app");
const outFile = join(root, "THIRD-PARTY-LICENSES.md");
const check = process.argv.includes("--check");

/** Must match `targets` in about.toml. */
const TARGETS = [
  "x86_64-pc-windows-msvc",
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
  "x86_64-apple-darwin",
  "aarch64-apple-darwin",
];
/** Bundled frontend packages: production dependencies plus the svelte / SvelteKit runtime. */
const NPM_ROOTS = [...Object.keys(readJson(join(app, "package.json")).dependencies ?? {}), "svelte", "@sveltejs/kit"].sort();
/** Dependencies imported by the client runtime of these build-time packages (all others: none). */
const NPM_RUNTIME_DEPS = { svelte: ["clsx", "devalue", "esm-env"], "@sveltejs/kit": ["devalue", "esm-env"] };
/** Packages without a license file of their own: the file of a package of the same project and license. */
const NPM_LICENSE_FALLBACK = { "@tauri-apps/plugin-dialog": "@tauri-apps/api" };
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)([-._].*)?$/i;

function readJson(p) {
  return JSON.parse(readFileSync(p, "utf8"));
}

function run(cmd, args, opts = {}) {
  return execFileSync(cmd, args, { cwd: root, encoding: "utf8", maxBuffer: 256 * 1024 * 1024, ...opts });
}

/** Line endings and trailing spaces unified, leading/trailing blank lines removed (indentation kept). */
const norm = (text) =>
  text
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+$/gm, "")
    .replace(/^\n+/, "")
    .trimEnd();
/** `A OR B` written in one order, so the same choice is not listed twice. */
const spdx = (expr) => (/^[\w.+-]+( OR [\w.+-]+)+$/.test(expr) ? expr.split(" OR ").sort().join(" OR ") : expr);
const byKey = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const cmpPkg = (a, b) => byKey(a.name, b.name) || byKey(a.version, b.version);

/** License files in the top directory of a package (and in a LICENSES/ subdirectory). */
function licenseFiles(dir) {
  const out = [];
  const scan = (d) => {
    if (!existsSync(d)) return;
    for (const n of readdirSync(d).sort()) {
      const p = join(d, n);
      if (statSync(p).isFile() && (LICENSE_FILE.test(n) || basename(d) === "LICENSES") && !/\.(spdx|json|js|ts|rs|toml)$/i.test(n)) {
        out.push(p);
      }
    }
  };
  scan(dir);
  scan(join(dir, "LICENSES"));
  return out;
}

// ---------------------------------------------------------------- Rust

/** `name version` of every crate compiled into the app or the CLI (normal dependencies only). */
function rustCrates() {
  const args = ["tree", "--workspace", "--locked", "-e", "normal", "--prefix", "none", "-f", "{p}"];
  for (const t of TARGETS) args.push("--target", t);
  const ws = new Set(workspaceMembers());
  const set = new Map();
  for (const line of run("cargo", args).split("\n")) {
    const m = /^(\S+) v(\S+)/.exec(line.trim());
    if (m && !ws.has(m[1])) set.set(`${m[1]} ${m[2]}`, { name: m[1], version: m[2] });
  }
  return [...set.values()].sort(cmpPkg);
}

let metadataCache;
function cargoMetadata() {
  metadataCache ??= JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked"]));
  return metadataCache;
}

function workspaceMembers() {
  const meta = cargoMetadata();
  const ids = new Set(meta.workspace_members);
  return meta.packages.filter((p) => ids.has(p.id)).map((p) => p.name);
}

// cargo-about sometimes returns an SPDX template even when the crate includes a license.
// For crates published without it, retain the notices from the upstream revision in
// .cargo_vcs_info.json or an author credit when the project provides no copyright line.
function completeNotice(entry, dir) {
  const { name } = entry.crate;
  const file = licenseFiles(dir).find((f) => /license[-_]mit$/i.test(basename(f))) ?? {
    chrono: join(dir, "LICENSE.txt"),
    "curve25519-dalek": join(dir, "LICENSE"),
    dpi: join(dir, "LICENSE-LIBM-MIT"),
    "brotli-decompressor": join(dir, "LICENSE"),
  }[name];
  if (file) {
    if (name === "brotli-decompressor") entry.id = "BSD-3-Clause";
    return readFileSync(file, "utf8");
  }
  const credit = {
    Inflector: "Copyright 2017 Josh Teeter",
    "alloc-stdlib": "Copyright (c) 2016 Dropbox, Inc.\nAll rights reserved.",
    "array-macro": "Copyright 2017 - 2022 Kamila Borowska <kamila@borowska.pw>",
    convert_case: "Author: David Purdum",
    dispatch2: "Authors: Mads Marquart, Mary and contributors",
    dlopen2: "Copyright (c) 2017 Szymon Wieloch\nCopyright (C) 2019 Ahmed Masud <ahmed.masud@saf.ai>\nCopyright (C) 2022 OpenByte <development.openbyte@gmail.com>",
    katexit: "Copyright (c) 2021 Toshiki Teramura (@termoshtt)",
    "mac-notification-sys": "Copyright (c) 2017 Felix Döring",
    objc2: "Authors: Mads Marquart and the objc2 contributors",
    openh264: "Wrapper code by Ralf Biedert",
    "webview2-com": "Copyright (c) 2021 Bill Avery",
  }[name.replace(/^(objc2(-.*)?|block2)$/, "objc2").replace(/^dlopen2_derive$/, "dlopen2").replace(/^webview2-com-.*/, "webview2-com")];
  if (!credit) throw new Error(`Missing copyright notice for ${name} ${entry.crate.version}`);
  return entry.text.replace(/^Copyright \(c\) <year> .*$/m, credit);
}

/** Groups (license id, text) → crates, from cargo-about plus the crates it missed. */
function rustGroups(crates) {
  const wanted = new Set(crates.map((c) => `${c.name} ${c.version}`));
  // cargo-about refuses to write to a redirected stdout on Windows, hence a temporary file.
  const tmp = mkdtempSync(join(tmpdir(), "plyline-licenses-"));
  let about;
  try {
    const json = join(tmp, "about.json");
    run("cargo", ["about", "generate", "--workspace", "--locked", "--format", "json", "-c", "about.toml", "-o", json], { stdio: ["ignore", "inherit", "inherit"] });
    about = readJson(json);
  } catch (e) {
    console.error("cargo-about failed – install it with `cargo install cargo-about --locked --features cli`.");
    throw e;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
  // Per crate: entries from real license files (or cargo-about's canonical text when the crate
  // ships none) win over license headers that cargo-about found in source files.
  const entries = []; // { id, text, crate, fromLicenseFile }
  for (const l of about.licenses) {
    const file = l.source_path ? basename(l.source_path) : "";
    const fromLicenseFile = !l.source_path || LICENSE_FILE.test(file) || /[\\/]LICENSES[\\/]/.test(l.source_path);
    for (const u of l.used_by) {
      const crate = { name: u.crate.name, version: u.crate.version };
      if (wanted.has(`${crate.name} ${crate.version}`)) entries.push({ id: l.id, text: l.text, crate, fromLicenseFile });
    }
  }
  const covered = new Set(entries.filter((e) => e.fromLicenseFile).map((e) => `${e.crate.name} ${e.crate.version} ${e.id}`));
  const kept = entries.filter((e) => e.fromLicenseFile || !covered.has(`${e.crate.name} ${e.crate.version} ${e.id}`));

  const found = new Set(kept.map((e) => `${e.crate.name} ${e.crate.version}`));
  const missing = crates.filter((c) => !found.has(`${c.name} ${c.version}`));
  if (missing.length) {
    const pkgs = cargoMetadata().packages;
    for (const c of missing) {
      const pkg = pkgs.find((p) => p.name === c.name && p.version === c.version);
      if (!pkg) throw new Error(`crate ${c.name} ${c.version} not found in cargo metadata`);
      const dir = dirname(pkg.manifest_path);
      const files = licenseFiles(dir);
      if (pkg.license_file) files.push(join(dir, pkg.license_file));
      if (!files.length) throw new Error(`no license file in ${c.name} ${c.version} (${pkg.license}) – add it by hand`);
      for (const f of [...new Set(files)]) kept.push({ id: pkg.license ?? "see text", text: readFileSync(f, "utf8"), crate: c, fromLicenseFile: true });
    }
  }
  const dirs = new Map(cargoMetadata().packages.map((p) => [`${p.name} ${p.version}`, dirname(p.manifest_path)]));
  for (const e of kept) {
    const dir = dirs.get(`${e.crate.name} ${e.crate.version}`);
    if (e.text.includes("<year>")) e.text = completeNotice(e, dir);
    const copyright = join(dir, "COPYRIGHT");
    if (existsSync(copyright)) {
      const notice = norm(readFileSync(copyright, "utf8"));
      if (!norm(e.text).includes(notice)) e.text = notice + "\n\n" + e.text;
    }
  }
  return group(kept.map((e) => ({ id: e.id, text: e.text, pkg: e.crate })));
}

// ---------------------------------------------------------------- npm

/** Resolves `name` from package directory `from` like Node does (nested node_modules first). */
function resolvePkg(name, from) {
  for (let d = from; d.startsWith(app); d = dirname(d)) {
    const p = join(d, "node_modules", name, "package.json");
    if (existsSync(p)) return dirname(p);
    if (d === app) break;
  }
  return null;
}

function npmPackages() {
  const seen = new Map();
  const queue = NPM_ROOTS.map((n) => [n, app]);
  while (queue.length) {
    const [name, from] = queue.shift();
    if (name.startsWith("@types/")) continue; // type declarations, never bundled
    const dir = resolvePkg(name, from);
    if (!dir) throw new Error(`npm package ${name} not installed – run npm ci`);
    if (seen.has(dir)) continue;
    const pj = readJson(join(dir, "package.json"));
    seen.set(dir, { name: pj.name, version: pj.version, license: pj.license ?? "", dir });
    for (const d of NPM_RUNTIME_DEPS[pj.name] ?? Object.keys(pj.dependencies ?? {})) queue.push([d, dir]);
  }
  const uniq = new Map();
  for (const p of seen.values()) uniq.set(`${p.name} ${p.version}`, p);
  return [...uniq.values()].sort(cmpPkg);
}

function npmGroups(pkgs) {
  const entries = [];
  for (const p of pkgs) {
    let files = licenseFiles(p.dir);
    if (!files.length && NPM_LICENSE_FALLBACK[p.name]) {
      const dir = resolvePkg(NPM_LICENSE_FALLBACK[p.name], app);
      files = dir ? licenseFiles(dir) : [];
    }
    if (!files.length) throw new Error(`no license file in npm package ${p.name} ${p.version} (${p.license}) – add a fallback`);
    for (const f of files) entries.push({ id: p.license || "see text", text: readFileSync(f, "utf8"), pkg: { name: p.name, version: p.version } });
  }
  return group(entries);
}

// ---------------------------------------------------------------- output

/** Merges entries with the same license id and text; sorted for a stable output. */
function group(entries) {
  const groups = new Map();
  for (const e of entries) {
    const text = norm(e.text);
    const key = `${spdx(e.id)}\u0000${text}`;
    if (!groups.has(key)) groups.set(key, { id: spdx(e.id), text, pkgs: new Map() });
    groups.get(key).pkgs.set(`${e.pkg.name} ${e.pkg.version}`, e.pkg);
  }
  const list = [...groups.values()].map((g) => ({ ...g, pkgs: [...g.pkgs.values()].sort(cmpPkg) }));
  return list.sort((a, b) => byKey(a.id, b.id) || cmpPkg(a.pkgs[0], b.pkgs[0]) || byKey(a.text, b.text));
}

function fence(text) {
  let f = "```";
  while (text.includes(f)) f += "`";
  return `${f}text\n${text}\n${f}`;
}

function section(title, intro, pkgs, groups) {
  const counts = new Map();
  for (const g of groups) for (const p of g.pkgs) counts.set(g.id, (counts.get(g.id) ?? new Set()).add(`${p.name} ${p.version}`));
  const lines = [`## ${title}`, "", intro, "", `${pkgs.length} packages. Licenses (number of packages):`, ""];
  for (const [id, s] of [...counts].sort((a, b) => byKey(a[0], b[0]))) lines.push(`- ${id}: ${s.size}`);
  for (const g of groups) {
    lines.push("", `### ${g.id}`, "", "Used by:", "");
    for (const p of g.pkgs) lines.push(`- ${p.name} ${p.version}`);
    lines.push("", fence(g.text));
  }
  return lines.join("\n");
}

const crates = rustCrates();
const pkgs = npmPackages();
const gst = norm(readFileSync(join(app, "scripts", "gst-plugin-tauri-0.0.2.md"), "utf8"));

function validateNotices(text) {
  if (text.includes("Copyright (c) <year>") || !TARGETS.every((target) => text.includes(target)) || !norm(text).includes(gst))
    throw new Error("Incomplete platform or copyright notices. Run npm run licenses.");
}

if (check) {
  const text = existsSync(outFile) ? readFileSync(outFile, "utf8") : "";
  validateNotices(text);
  const listed = new Set([...text.matchAll(/^- (\S+) (\S+)$/gm)].map((m) => `${m[1]} ${m[2]}`));
  const missing = [...crates, ...pkgs].map((p) => `${p.name} ${p.version}`).filter((k) => !listed.has(k));
  if (missing.length) {
    console.error(`THIRD-PARTY-LICENSES.md is out of date – run \`npm run licenses\` in app/. Missing:\n  ${missing.join("\n  ")}`);
    process.exit(1);
  }
  console.log(`THIRD-PARTY-LICENSES.md lists all ${crates.length} Rust crates and ${pkgs.length} npm packages.`);
} else {
  const groups = rustGroups(crates);
  const mpl = groups.filter((g) => g.id === "MPL-2.0").flatMap((g) => g.pkgs).sort(cmpPkg);
  const out = [
    "# Third-party licenses",
    "",
    "Full license texts of the third-party components shipped in Plyline Slicer (the desktop app",
    "and plyline-cli), grouped by identical text. The combined program is distributed under",
    "AGPL-3.0-only (see LICENSE). NOTICE describes the original AGPL-3.0-or-later code,",
    "adaptations from other slicers and additional components included by the packager.",
    "",
    "Generated by `npm run licenses` (app/scripts/third-party-licenses.mjs, cargo-about with",
    "about.toml) – do not edit by hand.",
    "",
    "## Source code of unmodified MPL-2.0 components",
    "",
    ...mpl.map(({ name, version }) => `- [${name} ${version}](https://crates.io/api/v1/crates/${name}/${version}/download)`),
    "",
    section(
      "Rust crates",
      `Normal (non-build, non-dev) dependencies of the Cargo workspace (the app and plyline-cli)\nfor ${TARGETS.join(", ")}.\nFor crates offered under several licenses the text of the license chosen in about.toml is\nreproduced; a heading with \`OR\` means the crate's own license files for that choice.`,
      crates,
      groups,
    ),
    "",
    section(
      "JavaScript packages and fonts",
      "Packages compiled into the frontend bundle: the production dependencies of app/package.json\n(three.js, Tauri API and dialog plugin, Inter / JetBrains Mono / Space Grotesk fonts) and the\nSvelte / SvelteKit client runtime, with the dependencies they bring in.",
      pkgs,
      npmGroups(pkgs),
    ),
    "",
    gst,
    "",
  ].join("\n");
  validateNotices(out);
  writeFileSync(outFile, out);
  console.log(`Wrote THIRD-PARTY-LICENSES.md: ${crates.length} Rust crates, ${pkgs.length} npm packages, ${(out.length / 1024).toFixed(0)} KiB.`);
}
