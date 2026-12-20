// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy wyboru drukarek z katalogu producentów (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  chosenCount,
  chosenOnly,
  downloadsFor,
  existingPrinters,
  initialVendor,
  limitModels,
  modelCount,
  myPrinterIds,
  nozzleLabel,
  printersOfPackages,
  queryWords,
  searchCatalog,
  toggleId,
  vendorKey,
  vendorOf,
} from "../src/lib/printerCatalog.ts";

const NOZZLES = [0.2, 0.4, 0.6, 0.8];
const model = (vendor, name, id) => ({
  id,
  model: name,
  cover: false,
  nozzles: NOZZLES.map((n) => ({ nozzle: n, printer: `${id}.${n}`, name: `${name} ${n} nozzle` })),
});

/** Syntetyczny katalog: 70 producentów × 15 modeli × 4 dysze (4200 drukarek) + Creality. */
function synthetic() {
  const vendors = [
    {
      name: "Creality",
      models: [model("Creality", "Creality K1", "creality.k1"), model("Creality", "Creality K1 Max", "creality.k1max")],
    },
  ];
  for (let v = 0; v < 70; v++) {
    const name = `Vendor ${String(v).padStart(2, "0")}`;
    vendors.push({ name, models: Array.from({ length: 15 }, (_, m) => model(name, `${name} Model ${m}`, `v${v}.m${m}`)) });
  }
  return vendors;
}
const catalog = synthetic();

test("query words normalise nozzle sizes", () => {
  assert.deepEqual(queryWords("  K1 Max  0,6mm "), ["k1", "max", "0.6"]);
  assert.deepEqual(queryWords("0.4MM hf"), ["0.4", "hf"]);
  assert.deepEqual(queryWords(""), []);
  assert.deepEqual(queryWords("   "), []);
  assert.deepEqual(queryWords("k1 0.6 mm"), ["k1", "0.6"]);
});

test("search across vendor, model and nozzle", () => {
  const r = searchCatalog(catalog, "k1 max 0.6");
  assert.equal(r.length, 1);
  assert.equal(r[0].name, "Creality");
  assert.deepEqual(r[0].models.map((m) => m.model), ["Creality K1 Max"]);
  assert.deepEqual(r[0].models[0].nozzles.map((n) => n.printer), ["creality.k1max.0.6"]);
  // Bez dyszy – wszystkie dysze modelu (obiekt bez kopii).
  const k1 = searchCatalog(catalog, "creality k1");
  assert.equal(modelCount(k1), 2);
  assert.equal(k1[0].models[0], catalog[0].models[0]);
  // Sama dysza pasuje wszędzie, zostaje jedna dysza na model.
  const all04 = searchCatalog(catalog, "0.4");
  assert.equal(modelCount(all04), 2 + 70 * 15);
  assert.ok(all04.every((v) => v.models.every((m) => m.nozzles.length === 1 && m.nozzles[0].nozzle === 0.4)));
  // Producent.
  assert.equal(modelCount(searchCatalog(catalog, "vendor 07")), 15);
  assert.deepEqual(searchCatalog(catalog, "k1 1.0"), []);
  assert.equal(searchCatalog(catalog, " "), catalog);
  // Liczba całkowita to słowo z nazwy, nie dysza: „4” nie wybiera wszystkich 0.4.
  assert.deepEqual(searchCatalog(catalog, "creality 4"), []);
  assert.equal(modelCount(searchCatalog(catalog, "vendor 05 model 4")), 2, "Model 4 and Model 14");
  // Słowo z nazwy presetu dyszy („nozzle”) i „mm” osobno.
  assert.equal(modelCount(searchCatalog(catalog, "k1 max 0.6 mm")), 1);
});

test("search over 4200 printers is fast", () => {
  const t = performance.now();
  for (const q of ["v", "ve", "ven", "vendor 3", "vendor 3 model 1", "vendor 3 model 1 0.6", "0.4", "k1 max 0.6"]) {
    searchCatalog(catalog, q);
  }
  const per = (performance.now() - t) / 8;
  assert.ok(per < 500, `${per.toFixed(1)} ms per search`);
});

test("counts, chosen-only view and initial vendor", () => {
  const chosen = new Set(["creality.k1max.0.4", "creality.k1max.0.6", "v3.m2.0.2"]);
  assert.equal(chosenCount(catalog[0], chosen), 2);
  const mine = chosenOnly(catalog, chosen);
  assert.deepEqual(mine.map((v) => v.name), ["Creality", "Vendor 03"]);
  assert.equal(mine[0].models.length, 1);
  assert.equal(mine[0].models[0].nozzles.length, 4, "all nozzles stay pickable");
  assert.equal(vendorOf(catalog, "v3.m2.0.2"), "v:Vendor 03");
  assert.equal(vendorOf(catalog, "nope"), null);
  assert.equal(initialVendor(catalog, ["user.printer", "v5.m1.0.4"], "creality.k1.0.4"), "v:Vendor 05");
  assert.equal(initialVendor(catalog, [], "creality.k1.0.4"), "v:Creality");
  assert.equal(initialVendor(catalog, [], ""), "v:Creality");
  assert.equal(initialVendor([], [], ""), null);
});

test("printers without a vendor keep their own key", () => {
  const other = { name: null, models: [model(null, "Lone", "lone")] };
  const named = { name: "Other", models: [model("Other", "X", "x")] };
  assert.equal(vendorKey(other), "");
  assert.equal(vendorKey(named), "v:Other");
  assert.equal(vendorOf([named, other], "lone.0.4"), "");
  assert.equal(initialVendor([other], [], ""), "");
  assert.equal(modelCount(searchCatalog([named, other], "lone")), 1);
});

test("limit models rendered at once", () => {
  const { vendors, hidden } = limitModels(catalog, 20);
  assert.equal(modelCount(vendors), 20);
  assert.equal(hidden, modelCount(catalog) - 20);
  assert.deepEqual(vendors.map((v) => v.name), ["Creality", "Vendor 00", "Vendor 01"]);
  assert.equal(vendors[0], catalog[0]);
  assert.equal(limitModels(catalog, 10_000).hidden, 0);
});

test("nozzle labels disambiguate variants of the same size", () => {
  const m = {
    id: "prusa.mk4s",
    model: "Original Prusa MK4S",
    cover: false,
    nozzles: [
      { nozzle: 0.4, printer: "a", name: "Original Prusa MK4S 0.4 nozzle" },
      { nozzle: 0.4, printer: "b", name: "Original Prusa MK4S HF0.4 nozzle" },
      { nozzle: 0.6, printer: "c", name: "Original Prusa MK4S 0.6 nozzle" },
    ],
  };
  assert.equal(nozzleLabel(m, m.nozzles[0]), "0.4 nozzle");
  assert.equal(nozzleLabel(m, m.nozzles[1]), "HF0.4 nozzle");
  assert.equal(nozzleLabel(m, m.nozzles[2]), "0.6 mm");
});

test("my printers: wizard choice, user printers and the current one only", () => {
  const presets = [
    { id: "sys.a", kind: "printer", origin: "system" },
    { id: "sys.b", kind: "printer", origin: "system" },
    { id: "sys.c", kind: "printer", origin: "system" },
    { id: "user.p", kind: "printer", origin: "user" },
    { id: "user.f", kind: "filament", origin: "user" },
  ];
  assert.deepEqual(myPrinterIds(["sys.b", "gone", "user.f"], presets, "sys.c"), ["sys.b", "user.p", "sys.c"]);
  assert.deepEqual(myPrinterIds(["sys.b"], presets, "sys.b"), ["sys.b", "user.p"]);
  assert.deepEqual(myPrinterIds([], presets, ""), ["user.p"]);
  assert.deepEqual(toggleId(["a", "b"], "a"), ["b"]);
  assert.deepEqual(toggleId(["a"], "b"), ["a", "b"]);
  assert.deepEqual(existingPrinters(["user.f", "sys.c", "gone", "user.p"], presets), ["sys.c", "user.p"]);
});

test("printers of not-installed packages name the packages to download", () => {
  const remote = (vendor, name, id, pkg) => ({ ...model(vendor, name, id), download: pkg });
  const cat = [
    { name: "Creality", models: [model("Creality", "K1", "creality.k1"), remote("Creality", "K2", "creality.k2", "creality")] },
    { name: "Elegoo", models: [remote("Elegoo", "Neptune 4", "elegoo.n4", "elegoo")] },
    { name: "Voron", models: [remote("Voron", "2.4", "voron.v24", "voron")] },
  ];
  assert.deepEqual(downloadsFor(cat, ["creality.k1.0.4"]), []);
  assert.deepEqual(downloadsFor(cat, ["voron.v24.0.6", "creality.k1.0.4", "creality.k2.0.4", "elegoo.n4.0.4", "elegoo.n4.0.6"]), [
    "creality",
    "elegoo",
    "voron",
  ]);
  assert.deepEqual(printersOfPackages(cat, ["elegoo"]), ["elegoo.n4.0.2", "elegoo.n4.0.4", "elegoo.n4.0.6", "elegoo.n4.0.8"]);
  assert.deepEqual(printersOfPackages(cat, []), []);
});
