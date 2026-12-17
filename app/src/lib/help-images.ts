// SPDX-License-Identifier: AGPL-3.0-or-later
// Ilustracje pomocy (F1): schematy SVG generowane w kodzie, w kolorach ról z podglądu.
// W tekście pomocy wstawiane znacznikiem [[img:nazwa]]. Napisy tłumaczone przez t() przy rysowaniu.

import { t } from "./i18n.svelte";

const C = {
  outer: "#f0a04b",
  inner: "#e6dc5a",
  sparse: "#c85050",
  solid: "#a05adc",
  top: "#f050a0",
  bridge: "#50a0f0",
  support: "#4fc3c8",
  iface: "#2878aa",
  skirt: "#5ac878",
  brim: "#3ca064",
  model: "#8a93a3",
  modelDark: "#5c6370",
  bed: "#3a3f48",
  text: "#c9ced6",
  muted: "#8a919c",
  line: "#3a3f49",
  red: "#e05555",
  nozzle: "#b8bec8",
  bg: "#16181c",
};

const f = (n: number) => +n.toFixed(2);
/** Napisy (także z plików tłumaczeń) wstawiane do SVG/HTML. */
const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

function svg(w: number, h: number, body: string): string {
  return `<svg viewBox="0 0 ${w} ${h}" xmlns="http://www.w3.org/2000/svg" font-family="system-ui, sans-serif" font-size="12">${body}</svg>`;
}
function text(x: number, y: number, s: string, opts: { size?: number; color?: string; anchor?: string; weight?: number } = {}) {
  return `<text x="${f(x)}" y="${f(y)}" fill="${opts.color ?? C.text}" font-size="${opts.size ?? 12}" text-anchor="${opts.anchor ?? "middle"}"${opts.weight ? ` font-weight="${opts.weight}"` : ""}>${esc(s)}</text>`;
}
function rect(x: number, y: number, w: number, h: number, fill: string, extra = "") {
  return `<rect x="${f(x)}" y="${f(y)}" width="${f(w)}" height="${f(h)}" fill="${fill}" ${extra}/>`;
}
/** Przekrój linii (prostokąt z zaokrąglonymi bokami). */
function bead(x: number, y: number, w: number, h: number, fill: string, stroke = "#00000055") {
  return `<rect x="${f(x)}" y="${f(y)}" width="${f(w)}" height="${f(h)}" rx="${f(h / 2)}" fill="${fill}" stroke="${stroke}" stroke-width="1"/>`;
}
function line(x1: number, y1: number, x2: number, y2: number, color = C.muted, extra = "") {
  return `<line x1="${f(x1)}" y1="${f(y1)}" x2="${f(x2)}" y2="${f(y2)}" stroke="${color}" ${extra}/>`;
}
function path(d: string, color: string, width = 2, extra = "") {
  return `<path d="${d}" fill="none" stroke="${color}" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round" ${extra}/>`;
}
const arrowDef = (id: string, color: string) =>
  `<defs><marker id="${id}" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M0 0L10 5L0 10z" fill="${color}"/></marker></defs>`;
function nozzle(x: number, y: number, s = 1) {
  // y = koniec dyszy
  return `<path d="M${f(x - 16 * s)} ${f(y - 40 * s)}h${f(32 * s)}v${f(18 * s)}l${f(-10 * s)} ${f(18 * s)}h${f(-12 * s)}l${f(-10 * s)} ${f(-18 * s)}z" fill="${C.nozzle}" stroke="#00000066"/>${rect(x - 3 * s, y - 4 * s, 6 * s, 4 * s, C.nozzle)}`;
}

/** Przekrój ściany: zwykłe vs cegiełkowe. */
function brick(): string {
  const rows = 8;
  const h = 18;
  const gap = 3;
  const col = (x0: number, alt: boolean) => {
    let s = "";
    for (let r = 0; r < rows; r++) {
      const y = 46 + r * (h + gap);
      const n = alt && r % 2 === 0 ? 2 : 3;
      const w = (150 - (n - 1) * 3) / n;
      for (let i = 0; i < n; i++) {
        const fill = i === 0 ? C.outer : C.inner;
        s += bead(x0 + i * (w + 3), y, w, h, alt && r % 2 === 0 ? (i === 0 ? "#f6be7e" : "#efe691") : fill);
      }
    }
    // linie styków
    const joints = alt ? [] : [x0 + 49.5, x0 + 100.5];
    for (const jx of joints) s += line(jx, 40, jx, 46 + rows * (h + gap), C.red, 'stroke-dasharray="4 3" stroke-width="1.5"');
    return s;
  };
  return svg(
    420,
    250,
    text(105, 22, t("Regular slicing"), { weight: 600, size: 14 }) +
      text(105, 38, t("perimeter seams in one line"), { color: C.muted, size: 11 }) +
      text(315, 22, t("Brick layers"), { weight: 600, size: 14 }) +
      text(315, 38, t("alternating seams"), { color: C.muted, size: 11 }) +
      col(30, false) +
      col(240, true) +
      text(105, 238, t("3 × 0.45 mm on every layer"), { color: C.muted, size: 11 }) +
      text(315, 238, t("every other layer 2 × ~0.65 mm"), { color: C.muted, size: 11 }) +
      text(14, 140, t("outer"), { color: C.muted, size: 10, anchor: "middle" }),
  );
}

/** Schodkowanie przy różnej wysokości warstwy. */
function layerHeight(): string {
  const stair = (x0: number, step: number, label: string) => {
    let s = "";
    const base = 190;
    const R = 140;
    for (let y = 0; y < R; y += step) {
      const yy = y + step / 2;
      const w = Math.sqrt(Math.max(0, R * R - yy * yy));
      s += bead(x0, base - y - step, w * 0.95, step - 1, C.outer, "none");
    }
    s += path(`M${x0} ${base - R} A ${R * 0.95} ${R} 0 0 1 ${x0 + R * 0.95} ${base}`, C.text, 1.5, 'stroke-dasharray="4 3"');
    return s + text(x0 + 70, base + 22, label, { color: C.text });
  };
  return svg(
    400,
    230,
    rect(0, 190, 400, 4, C.bed) + stair(20, 28, t("0.28 mm layers – faster")) + stair(220, 10, t("0.1 mm layers – smoother")),
  );
}

/** Szerokość linii i wysokość warstwy w przekroju. */
function lineWidth(): string {
  const defs = arrowDef("a1", C.text);
  let s = defs;
  for (let r = 0; r < 3; r++) for (let i = 0; i < 4; i++) s += bead(60 + i * 64, 70 + r * 34, 66, 32, i === 0 ? C.outer : C.inner);
  s += path("M60 52 H126", C.text, 1.5, 'marker-start="url(#a1)" marker-end="url(#a1)"');
  s += text(93, 44, t("line width"));
  s += path("M330 70 V102", C.text, 1.5, 'marker-start="url(#a1)" marker-end="url(#a1)"');
  s += text(338, 90, t("layer height"), { anchor: "start" });
  s += rect(40, 172, 320, 6, C.bed) + text(200, 196, t("bed"), { color: C.muted });
  return svg(460, 205, s);
}

/** Widok z góry: obwody, wypełnienie, przekrój z powłokami. */
function walls(): string {
  let s = "";
  const x = 20,
    y = 20,
    S = 170;
  s += rect(x, y, S, S, "none", `stroke="${C.outer}" stroke-width="7" rx="6"`);
  s += rect(x + 9, y + 9, S - 18, S - 18, "none", `stroke="${C.inner}" stroke-width="7" rx="4"`);
  s += rect(x + 18, y + 18, S - 36, S - 36, "none", `stroke="${C.inner}" stroke-width="7" rx="3"`);
  s += `<clipPath id="wclip"><rect x="${x + 22}" y="${y + 22}" width="${S - 44}" height="${S - 44}"/></clipPath><g clip-path="url(#wclip)">`;
  for (let k = -S; k < S + 22; k += 22) {
    s += line(x + k, y, x + k + S, y + S, C.sparse, 'stroke-width="3"');
    s += line(x + k, y + S, x + k + S, y, C.sparse, 'stroke-width="3"');
  }
  s += "</g>";
  s += text(x + S / 2, y + S + 22, t("top view: 3 walls + infill"));
  // przekrój
  const X = 250,
    Y = 30,
    W = 190;
  for (let r = 0; r < 10; r++) {
    const yy = Y + r * 16;
    const shell = r < 3 || r >= 8;
    s += bead(X, yy, 14, 14, C.outer, "none") + bead(X + W - 14, yy, 14, 14, C.outer, "none");
    if (shell) s += rect(X + 16, yy + 1, W - 32, 12, r < 3 ? C.top : C.solid, 'rx="5"');
    else for (let i = 0; i < 5; i++) s += rect(X + 30 + i * 32, yy + 1, 10, 12, C.sparse, 'rx="4"');
  }
  s += text(X + W + 8, Y + 26, t("top"), { anchor: "start", color: C.top });
  s += text(X + W + 8, Y + 92, t("sparse"), { anchor: "start", color: C.sparse });
  s += text(X + W + 8, Y + 150, t("bottom"), { anchor: "start", color: C.solid });
  s += text(X + W / 2, Y + 192, t("cross-section: top and bottom shells"));
  return svg(500, 235, s);
}

/** Pozycje szwu na walcu (widok z góry). */
function seam(): string {
  const items: [string, number[]][] = [
    ["aligned", [200, 200, 200, 200]],
    ["rear", [270, 270, 270, 270]],
    ["nearest", [200, 215, 190, 230]],
    ["random", [20, 140, 250, 330]],
  ];
  let s = "";
  items.forEach(([name, angles], i) => {
    const cx = 60 + i * 115,
      cy = 80;
    for (let k = 0; k < 4; k++) {
      const r = 44 - k * 9;
      s += `<circle cx="${cx}" cy="${cy}" r="${r}" fill="none" stroke="${k === 0 ? C.outer : C.model}" stroke-width="${k === 0 ? 4 : 1}"/>`;
    }
    for (let k = 0; k < 4; k++) {
      const a = (angles[k] * Math.PI) / 180;
      s += `<circle cx="${f(cx + 44 * Math.cos(a))}" cy="${f(cy + 44 * Math.sin(a))}" r="4.5" fill="${C.red}" opacity="${1 - k * 0.2}"/>`;
    }
    s += text(cx, 148, name, { weight: 600 });
  });
  s += text(230, 172, t("red dots – seam of successive layers; back of the model at the top"), { color: C.muted, size: 11 });
  return svg(460, 182, s);
}

/** Próg nawisu. */
function overhang(): string {
  let s = arrowDef("a2", C.text);
  s += rect(0, 200, 460, 6, C.bed);
  s += `<path d="M60 200 V60 H140 L230 150 H330 V200 Z" fill="${C.model}"/>`;
  s += `<path d="M140 60 H260 L270 70 H150Z" fill="${C.modelDark}"/>`;
  // podpora pod płaskim nawisem
  s += `<path d="M150 72 H262 V200 H150Z" fill="${C.support}" opacity="0.35"/>`;
  s += line(140, 60, 140, 150, C.text, 'stroke-dasharray="3 3"');
  s += path("M140 105 A45 45 0 0 0 172 92", C.text, 1.5);
  s += text(170, 120, t("angle from vertical"), { anchor: "start", size: 11 });
  s += text(300, 40, t("overhang more horizontal than the threshold"), { color: C.support, size: 11 });
  s += text(300, 54, t("→ support (blue)"), { color: C.support, size: 11 });
  s += text(400, 140, t("steep: no support"), { color: C.muted, size: 11 });
  return svg(460, 215, s);
}

/** Podpory zwykłe i drzewiaste. */
function supportTypes(): string {
  let s = rect(0, 200, 480, 6, C.bed);
  // zwykłe
  s += `<path d="M20 200 V40 H200 V70 H50 V200Z" fill="${C.model}"/>`;
  s += rect(56, 72, 140, 10, C.iface);
  for (let i = 0; i < 7; i++) s += rect(60 + i * 20, 82, 6, 118, C.support);
  s += text(110, 222, t("normal – vertical columns"), { size: 11 });
  // drzewo
  s += `<path d="M260 200 V40 H460 V70 H290 V200Z" fill="${C.model}"/>`;
  const tips = [310, 345, 380, 415, 448];
  for (const t of tips) s += path(`M${t} 72 C ${t} 110, 380 130, 380 160`, C.support, 5);
  s += path("M380 160 V200", C.support, 12);
  s += text(370, 222, t("tree – branches merging into a trunk"), { size: 11 });
  return svg(480, 232, s);
}

/** Odstępy podpory od modelu. */
function supportGap(): string {
  let s = arrowDef("a3", C.text) + rect(0, 200, 420, 6, C.bed);
  s += `<path d="M30 200 V40 H330 V80 H120 V200Z" fill="${C.model}"/>`;
  s += rect(140, 92, 170, 12, C.iface) + rect(140, 104, 170, 96, C.support, 'opacity="0.55"');
  s += path("M320 80 V92", C.text, 1.5, 'marker-start="url(#a3)" marker-end="url(#a3)"');
  s += text(328, 90, t("top Z distance"), { anchor: "start", size: 11 });
  s += path("M120 150 H140", C.text, 1.5, 'marker-start="url(#a3)" marker-end="url(#a3)"');
  s += path("M130 156 V178", C.text, 1, 'stroke-dasharray="2 2"');
  s += text(130, 192, t("XY distance"), { size: 11 });
  s += text(225, 126, t("interface"), { size: 11, color: "#fff" });
  s += text(225, 165, t("base"), { size: 11, color: "#fff" });
  return svg(420, 215, s);
}

/** Retrakcja i z-hop. */
function retraction(): string {
  let s = arrowDef("a4", C.red) + rect(0, 170, 460, 6, C.bed);
  s += rect(40, 150, 120, 20, C.outer, 'rx="9"') + rect(300, 150, 120, 20, C.outer, 'rx="9"');
  s += nozzle(160, 148);
  s += path("M160 100 V80", C.red, 2.5, 'marker-end="url(#a4)"');
  s += text(172, 90, t("1. retraction"), { anchor: "start", color: C.red, size: 11 });
  s += path("M168 140 L182 118 H278 L292 140", C.bridge, 2, 'stroke-dasharray="6 4" marker-end="url(#a4)"');
  s += text(230, 72, t("2. z-hop + travel move"), { color: C.bridge, size: 11 });
  s += path("M230 78 V112", C.bridge, 1, 'stroke-dasharray="2 2"');
  s += nozzle(300, 148);
  s += text(300, 200, t("3. deretraction and printing"), { size: 11 });
  return svg(460, 210, s);
}

/** Stopa słonia. */
function elephant(): string {
  let s = rect(0, 180, 440, 6, C.bed);
  const stack = (x: number, comp: boolean) => {
    let r = "";
    for (let i = 0; i < 6; i++) {
      const y = 160 - i * 20;
      const bulge = i === 0 ? (comp ? 0 : 14) : 0;
      const yb = i === 0 && !comp ? y + 4 : y;
      r += rect(x - bulge, yb, 140 + 2 * bulge, i === 0 && !comp ? 15 : 19, i === 0 ? C.outer : C.model, 'rx="7"');
    }
    return r;
  };
  s += stack(40, false) + stack(260, true);
  s += line(40, 30, 40, 182, C.text, 'stroke-dasharray="3 3"') + line(260, 30, 260, 182, C.text, 'stroke-dasharray="3 3"');
  s += text(110, 205, t("no compensation – spread 1st layer"), { size: 11 });
  s += text(330, 205, t("with compensation – straight wall"), { size: 11 });
  return svg(440, 215, s);
}

/** Skirt i brim z góry. */
function adhesion(): string {
  let s = "";
  const obj = (cx: number) => rect(cx - 45, 50, 90, 90, C.model, 'rx="6"');
  s += obj(110) + rect(110 - 75, 20, 150, 150, "none", `stroke="${C.skirt}" stroke-width="3" rx="16"`);
  s += text(110, 195, t("skirt – outline at a distance"), { size: 11 });
  for (let k = 1; k <= 5; k++) s += rect(330 - 45 - k * 5, 50 - k * 5, 90 + k * 10, 90 + k * 10, "none", `stroke="${C.brim}" stroke-width="3" rx="${6 + k * 4}"`);
  s += obj(330);
  s += text(330, 195, t("brim – rim attached to the model"), { size: 11 });
  return svg(440, 205, s);
}

/** Wzory wypełnienia. */
function infill(): string {
  const S = 100;
  let id = 0;
  const box = (x: number, y: number, label: string, body: string) => {
    id++;
    return `<g><clipPath id="ic${id}"><rect x="${x}" y="${y}" width="${S}" height="${S}" rx="4"/></clipPath>${rect(x, y, S, S, C.bg, `stroke="${C.outer}" stroke-width="4" rx="4"`)}<g clip-path="url(#ic${id})">${body}</g>${text(x + S / 2, y + S + 18, label, { weight: 600 })}</g>`;
  };
  const sw = 'stroke-width="2.6"';
  const family = (x: number, y: number, deg: number, gap: number, off = 0) => {
    let r = "";
    const a = (deg * Math.PI) / 180;
    const [dx, dy] = [Math.cos(a), Math.sin(a)];
    const [nx, ny] = [-dy, dx];
    const cx = x + S / 2, cy = y + S / 2;
    for (let k = -100 + off; k <= 100; k += gap) {
      const px = cx + nx * k, py = cy + ny * k;
      r += line(px - dx * 120, py - dy * 120, px + dx * 120, py + dy * 120, C.sparse, sw);
    }
    return r;
  };
  const row1 = 14, row2 = 152;
  let s = "";
  s += box(14, row1, "grid", family(14, row1, 45, 16) + family(14, row1, -45, 16));
  s += box(134, row1, "lines", family(134, row1, 45, 11));
  s += box(254, row1, "cubic", family(254, row1, 0, 22, 4) + family(254, row1, 60, 22, 12) + family(254, row1, 120, 22, 18));
  let conc = "";
  for (let r = 0; r < 5; r++) conc += rect(374 + 8 + r * 10, row1 + 8 + r * 10, S - 16 - r * 20, S - 16 - r * 20, "none", `stroke="${C.sparse}" ${sw} rx="3"`);
  s += box(374, row1, "concentric", conc);
  // gyroid: faliste linie, co druga w przeciwfazie
  let gy = "";
  for (let k = 0; k < 9; k++) {
    let d = "";
    for (let i = 0; i <= 40; i++) {
      const xx = 14 + (i / 40) * S;
      const yy = row2 + 6 + k * 12 + Math.sin((i / 40) * Math.PI * 4 + (k % 2) * Math.PI) * 4.5;
      d += `${i ? "L" : "M"}${f(xx)} ${f(yy)}`;
    }
    gy += path(d, C.sparse, 2.6);
  }
  s += box(14, row2, "gyroid", gy);
  // honeycomb
  let hc = "";
  const a = 11, w = Math.sqrt(3) * a;
  for (let j = -1; j < 8; j++)
    for (let i = -1; i < 7; i++) {
      const cx = 134 + i * w + (j % 2 ? w / 2 : 0), cy = row2 + j * 1.5 * a;
      let d = "";
      for (let k = 0; k < 6; k++) {
        const ang = Math.PI / 6 + (k * Math.PI) / 3;
        d += `${k ? "L" : "M"}${f(cx + a * Math.cos(ang))} ${f(cy + a * Math.sin(ang))}`;
      }
      hc += path(d + "Z", C.sparse, 2.2);
    }
  s += box(134, row2, "honeycomb", hc);
  // concentric: pętle równoległe do ścian
  let cc = "";
  for (let i = 0; i < 4; i++) cc += rect(254 + 6 + i * 11, row2 + 6 + i * 11, S - 12 - i * 22, S - 12 - i * 22, "none", `stroke="${C.sparse}" stroke-width="2.2"`);
  s += box(254, row2, "concentric", cc);
  // prasowanie w miniaturze
  let ir = rect(374, row2 + 60, S, 14, C.top);
  for (let i = 0; i < 25; i++) ir += line(378 + i * 3.8, row2 + 56, 378 + i * 3.8, row2 + 60, "#ff9a9a", 'stroke-width="1"');
  ir += nozzle(430, row2 + 55, 0.9);
  s += box(374, row2, t("ironing"), ir);
  return svg(490, 290, s);
}

/** Prasowanie. */
function ironing(): string {
  let s = arrowDef("a6", C.text) + rect(0, 170, 460, 6, C.bed);
  for (let r = 0; r < 4; r++) s += rect(40, 150 - r * 16, 380, 15, r === 3 ? C.top : C.model, 'rx="6"');
  // chropowata vs gładka powierzchnia
  let rough = "";
  for (let i = 0; i < 20; i++) rough += `<circle cx="${50 + i * 9}" cy="102" r="3" fill="${C.top}"/>`;
  s += rough;
  s += rect(232, 99, 188, 4, "#ff9a9a", 'rx="2"');
  s += nozzle(232, 98);
  s += path("M262 70 H330", C.text, 1.5, 'marker-end="url(#a6)"');
  s += text(140, 60, t("after printing: line ridges"), { size: 11, color: C.top });
  s += text(340, 60, t("ironing: 10–20% flow,"), { size: 11, color: "#ff9a9a" });
  s += text(340, 74, t("lines every 0.1 mm – smooth"), { size: 11, color: "#ff9a9a" });
  return svg(460, 190, s);
}

/** Tryb wazy. */
function vase(): string {
  let s = rect(0, 196, 300, 6, C.bed);
  s += rect(90, 184, 120, 12, C.solid, 'rx="4"');
  let d = "";
  for (let i = 0; i <= 300; i++) {
    const t = i / 300;
    const ang = t * Math.PI * 2 * 9;
    const y = 182 - t * 150;
    const r = 60 - 14 * Math.sin(t * Math.PI);
    d += `${i ? "L" : "M"}${f(150 + r * Math.cos(ang))} ${f(y + 8 * Math.sin(ang))}`;
  }
  s += path(d, C.outer, 2);
  s += text(150, 22, t("one continuous spiral, Z rises during each revolution"), { size: 11 });
  return svg(300, 210, s);
}

/** Zmienna wysokość warstw: przekrój kopuły ze stałymi i zmiennymi warstwami. */
function adaptive(): string {
  let s = rect(0, 196, 460, 6, C.bed);
  const R = 90;
  const dome = (cx: number, heights: number[]) => {
    let out = "";
    let z = 0;
    for (const h0 of heights) {
      const h = Math.min(h0, R - z);
      const zm = Math.min(z + h / 2, R);
      const half = Math.sqrt(Math.max(R * R - zm * zm, 0));
      out += rect(cx - half, 196 - z - h, 2 * half, h, C.outer, `stroke="${C.bed}" stroke-width="0.6"`);
      z += h;
      if (z >= R) break;
    }
    let d = "";
    for (let i = 0; i <= 60; i++) {
      const a = (Math.PI * i) / 60;
      d += `${i ? "L" : "M"}${f(cx + R * Math.cos(a))} ${f(196 - R * Math.sin(a))}`;
    }
    return out + path(d, C.text, 1.2, 'stroke-dasharray="3 3" fill="none"');
  };
  const fixed = Array(13).fill(7.5);
  const ada: number[] = [];
  for (let z = 0; z < R; ) {
    const nz = Math.min(Math.max(z / R, 0.05), 1);
    const h = Math.min(Math.max(2.8 / nz, 2.8), 11);
    ada.push(h);
    z += h;
  }
  s += dome(115, fixed) + dome(345, ada);
  s += text(115, 22, t("constant height: steps on the dome"), { size: 11 });
  s += text(345, 22, t("adaptive: thin on slopes, thick on walls"), { size: 11 });
  return svg(460, 210, s);
}

/** Cienkie ściany i szczeliny: klin z linią środkową o zmiennej szerokości. */
function thin(): string {
  let s = "";
  // Klin: od lewej wąski, w prawo coraz szerszy.
  const top = (x: number) => 100 - (4 + x * 0.09);
  const bot = (x: number) => 100 + (4 + x * 0.09);
  s += `<path d="M20 ${f(top(0))} L440 ${f(top(420))} L440 ${f(bot(420))} L20 ${f(bot(0))}Z" fill="${C.model}55" stroke="${C.modelDark}"/>`;
  // Linia środkowa (cienka ściana) aż do miejsca, gdzie mieści się obwód.
  for (let x = 20; x < 230; x += 10) {
    const w = (bot(x - 20) - top(x - 20)) * 0.95;
    s += line(x, 100, x + 10, 100, C.outer, `stroke-width="${f(w)}"`);
  }
  // Obwód i szczelina w środku.
  s += `<path d="M440 ${f(top(420) + 7)} L230 ${f(top(210) + 7)} L230 ${f(bot(210) - 7)} L440 ${f(bot(420) - 7)}" fill="none" stroke="${C.outer}" stroke-width="13"/>`;
  for (let x = 240; x < 440; x += 10) {
    const w = Math.max(bot(x - 20) - top(x - 20) - 28, 0) * 0.9;
    s += line(x, 100, x + 10, 100, "#ffffff", `stroke-width="${f(w)}"`);
  }
  s += text(120, 40, t("thin wall: center line,"), { size: 11, color: C.outer });
  s += text(120, 54, t("width = fragment thickness"), { size: 11, color: C.outer });
  s += text(370, 170, t("gap between walls"), { size: 11 });
  s += text(370, 184, t("filled with a line of its width"), { size: 11 });
  return svg(460, 200, s);
}

/** Etykiety obiektów i KAMP. */
function kamp(): string {
  let s = rect(20, 20, 300, 200, C.bed, 'rx="8"');
  for (let i = 0; i <= 10; i++) s += line(20 + i * 30, 20, 20 + i * 30, 220, "#ffffff10");
  for (let i = 0; i <= 6; i++) s += line(20, 20 + i * 33.3, 320, 20 + i * 33.3, "#ffffff10");
  // obszar adaptacyjnej siatki
  s += rect(80, 70, 170, 110, `${C.bridge}22`, `stroke="${C.bridge}" stroke-dasharray="5 4"`);
  for (let i = 0; i < 5; i++) for (let j = 0; j < 4; j++) s += `<circle cx="${92 + i * 36.5}" cy="${82 + j * 28.7}" r="2.5" fill="${C.bridge}"/>`;
  s += `<path d="M95 85 L150 85 L160 120 L120 160 L95 140Z" fill="${C.model}" stroke="${C.outer}" stroke-width="2"/>`;
  s += `<circle cx="205" cy="125" r="32" fill="${C.model}" stroke="${C.outer}" stroke-width="2"/>`;
  s += text(126, 120, "A", { weight: 700 }) + text(205, 129, "B", { weight: 700 });
  s += nozzle(258, 62, 0.7);
  s += text(330, 40, t("object outlines"), { anchor: "start", color: C.outer, size: 11 });
  s += text(330, 54, "EXCLUDE_OBJECT_DEFINE", { anchor: "start", color: C.muted, size: 10 });
  s += text(330, 96, t("bed mesh only"), { anchor: "start", color: C.bridge, size: 11 });
  s += text(330, 110, t("under the objects (KAMP)"), { anchor: "start", color: C.bridge, size: 11 });
  s += text(330, 152, t("Smart Park: the nozzle waits"), { anchor: "start", color: C.nozzle, size: 11 });
  s += text(330, 166, t("next to the print"), { anchor: "start", color: C.nozzle, size: 11 });
  return svg(480, 235, s);
}

/** Kolejność ścian. */
function wallOrder(): string {
  let s = arrowDef("a5", C.text);
  const block = (x: number, order: number[], label: string) => {
    let r = "";
    const fills = [C.outer, C.inner, C.inner];
    for (let i = 0; i < 3; i++) {
      r += bead(x + i * 46, 50, 44, 26, fills[i]);
      r += text(x + i * 46 + 22, 68, String(order[i]), { weight: 700, color: "#1a1a1a" });
    }
    r += text(x + 68, 104, label, { size: 11 });
    return r;
  };
  s += text(60, 36, t("outside"), { color: C.muted, size: 10 }) + text(300, 36, t("outside"), { color: C.muted, size: 10 });
  s += block(40, [3, 2, 1], t("inner_outer – from the inside")) + block(280, [1, 2, 3], t("outer_inner – from the outside"));
  return svg(460, 115, s);
}

/** Most. */
function bridge(): string {
  let s = rect(0, 190, 440, 6, C.bed);
  s += `<path d="M40 190 V60 H120 V190Z M320 190 V60 H400 V190Z" fill="${C.model}"/>`;
  for (let i = 0; i < 6; i++) s += line(110, 62 + i * 3.2, 330, 62 + i * 3.2, C.bridge, 'stroke-width="2.6"');
  s += path("M120 80 Q 220 104 320 80", C.red, 1.5, 'stroke-dasharray="4 3"');
  s += text(220, 50, t("bridge lines stretched over the gap"), { color: C.bridge, size: 11 });
  s += text(220, 125, t("too fast / too hot → sagging"), { color: C.red, size: 11 });
  return svg(440, 205, s);
}

export const IMAGES: Record<string, { svg: () => string; caption: string }> = {
  brick: { svg: brick, get caption() { return t("Wall cross-section: regular slicing and brick layers"); } },
  layer_height: { svg: layerHeight, get caption() { return t("Layer height and stair-stepping on curves"); } },
  line_width: { svg: lineWidth, get caption() { return t("Line width and layer height in cross-section"); } },
  walls: { svg: walls, get caption() { return t("Walls, infill and shells"); } },
  seam: { svg: seam, get caption() { return t("Seam position"); } },
  overhang: { svg: overhang, get caption() { return t("Overhang threshold"); } },
  support_types: { svg: supportTypes, get caption() { return t("Normal and tree supports"); } },
  support_gap: { svg: supportGap, get caption() { return t("Support distances from the model"); } },
  retraction: { svg: retraction, get caption() { return t("Retraction, z-hop and travel move"); } },
  elephant: { svg: elephant, get caption() { return t("Elephant foot compensation"); } },
  adhesion: { svg: adhesion, get caption() { return t("Skirt and brim"); } },
  infill: { svg: infill, get caption() { return t("Infill patterns"); } },
  kamp: { svg: kamp, get caption() { return t("Object labels, adaptive mesh (KAMP) and Smart Park"); } },
  wall_order: { svg: wallOrder, get caption() { return t("Wall printing order"); } },
  bridge: { svg: bridge, get caption() { return t("Bridge"); } },
  ironing: { svg: ironing, get caption() { return t("Top surface ironing"); } },
  vase: { svg: vase, get caption() { return t("Vase mode (spiral)"); } },
  adaptive: { svg: adaptive, get caption() { return t("Adaptive layer height"); } },
  thin: { svg: thin, get caption() { return t("Thin walls and gap fill"); } },
};

/** Ilustracja wyświetlana przy opisie ustawienia. */
export const SETTING_IMAGE: Record<string, string> = {
  brick_layers: "brick",
  layer_height: "layer_height",
  initial_layer_height: "layer_height",
  line_width: "line_width",
  outer_wall_line_width: "line_width",
  inner_wall_line_width: "line_width",
  wall_loops: "walls",
  top_shell_layers: "walls",
  bottom_shell_layers: "walls",
  top_shell_thickness: "walls",
  bottom_shell_thickness: "walls",
  sparse_infill_density: "infill",
  sparse_infill_pattern: "infill",
  seam_position: "seam",
  wall_sequence: "wall_order",
  support_threshold_angle: "overhang",
  enable_support: "overhang",
  support_type: "support_types",
  support_top_z_distance: "support_gap",
  support_object_xy_distance: "support_gap",
  support_interface_layers: "support_gap",
  support_style: "support_types",
  retraction_length: "retraction",
  z_hop: "retraction",
  retract_before_travel: "retraction",
  elephant_foot_compensation: "elephant",
  skirt_loops: "adhesion",
  skirt_distance: "adhesion",
  brim_type: "adhesion",
  brim_width: "adhesion",
  brim_object_gap: "adhesion",
  skirt_height: "adhesion",
  label_objects: "kamp",
  bridge_speed: "bridge",
  ironing_type: "ironing",
  ironing_flow: "ironing",
  ironing_spacing: "ironing",
  ironing_speed: "ironing",
  spiral_mode: "vase",
  adaptive_layer_height: "adaptive",
  detect_thin_wall: "thin",
  gap_fill: "thin",
  adaptive_layer_quality: "adaptive",
  bridge_flow: "bridge",
  overhang_fan_speed: "bridge",
};

export function figure(name: string): string {
  const img = IMAGES[name];
  if (!img) return "";
  return `<figure class="help-fig">${img.svg()}<figcaption>${esc(img.caption)}</figcaption></figure>`;
}
