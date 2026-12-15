<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Widok 3D: stół, obiekty z uchwytami (przesuń / obróć / skaluj / połóż na ścianie),
     malowanie szwu i podpór na modelu oraz podgląd ścieżek po cięciu. Z do góry, jednostki: mm. -->
<script lang="ts">
  import * as THREE from "three";
  import { untrack } from "svelte";
  import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
  import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
  import type { Bed, ObjectPaint, PaintChannel, PlateObject } from "./scene";
  import { copyChannel, fitsBed, getNode, newPaint, paintCount, placement, setNode, PAINT_NONE, PAINT_OFF, PAINT_ON } from "./scene";
  import { forEachLeaf, paintSphere } from "./paint";
  import type { PreviewGeometry } from "./preview";
  import { nozzleAt } from "./preview";

  export type Tool = "select" | "move" | "rotate" | "scale" | "layflat" | "paint";
  /** Tryb pędzla: szew, wymuszenie podpór, blokada podpór, gumka. */
  export type PaintMode = "seam" | "enforce" | "block" | "erase";
  export type ObjectChange = Partial<Pick<PlateObject, "x" | "y" | "rot" | "scale" | "changes" | "ranges" | "paint">>;

  interface Props {
    bed: Bed;
    objects: PlateObject[];
    selected: number[];
    mode: "prepare" | "preview";
    tool: Tool;
    preview: PreviewGeometry | null;
    layerLo: number;
    layerHi: number;
    /** Liczba ścieżek widocznych w najwyższej warstwie (-1 = wszystkie). */
    move: number;
    showTravel: boolean;
    /** Znaczniki szwów i retrakcji w podglądzie. */
    showSeams?: boolean;
    showRetracts?: boolean;
    /** Nowo odsłaniane warstwy wpadają z góry (animacja wejścia w podgląd). */
    dropIn?: boolean;
    onselect: (id: number | null, additive: boolean) => void;
    onchange: (id: number, change: ObjectChange) => void;
    /** Zakończone pociągnięcie pędzlem: nowe malowanie obiektu (jeden krok cofania). */
    onpaint?: (id: number, paint: ObjectPaint | undefined) => void;
    /** Kolor filamentu (`#RRGGBB`, także z kanałem alfa); pusty = kolor motywu. */
    /** Kolor każdego filamentu (indeks = numer filamentu − 1). */
    modelColors?: string[];
    /** Narzędzie „Maluj”: tryb i promień pędzla [mm] (0 = jeden trójkąt). */
    paintMode?: PaintMode;
    brush?: number;
  }
  let {
    bed,
    objects,
    selected,
    mode,
    tool,
    preview,
    layerLo,
    layerHi,
    move,
    showTravel,
    showSeams = false,
    showRetracts = false,
    dropIn = false,
    onselect,
    onchange,
    onpaint,
    modelColors = [],
    paintMode = "seam",
    brush = 2,
  }: Props = $props();

  /** `#RRGGBB` z wartości ustawienia albo null. */
  function filamentColor(c: string): string | null {
    const m = /^#?([0-9a-fA-F]{6})(?:[0-9a-fA-F]{2})?$/.exec(c.trim());
    return m ? `#${m[1]}` : null;
  }

  let host: HTMLDivElement;
  let renderer: THREE.WebGLRenderer | undefined;
  let scene: THREE.Scene | undefined;
  let camera: THREE.PerspectiveCamera | undefined;
  let orbit: OrbitControls | undefined;
  let gizmo: TransformControls | undefined;
  let bedGroup: THREE.Group | undefined;
  const meshes = new Map<number, THREE.Mesh>();
  let previewMesh: THREE.Mesh | undefined;
  let travelLines: THREE.LineSegments | undefined;
  let seamDots: THREE.Points | undefined;
  let retractDots: THREE.Points | undefined;
  /** Okrągły znacznik (punkt jako kółko z obwódką), rozmiar w pikselach ekranu. */
  function dotMaterial(color: string): THREE.PointsMaterial {
    const cv = document.createElement("canvas");
    cv.width = cv.height = 64;
    const g = cv.getContext("2d")!;
    g.beginPath();
    g.arc(32, 32, 25, 0, Math.PI * 2);
    g.fillStyle = color;
    g.fill();
    g.lineWidth = 8;
    g.strokeStyle = "#111318";
    g.stroke();
    const tex = new THREE.CanvasTexture(cv);
    const m = new THREE.PointsMaterial({ size: 12, sizeAttenuation: false, map: tex, transparent: true, alphaTest: 0.3 });
    // Znacznik leży na osi linii, więc sama ścieżka go zasłaniała: przesuwamy go o 1.5 mm w stronę
    // kamery (w przestrzeni widoku) – wystaje z linii, ale nadal chowa się za dalszą częścią modelu.
    m.onBeforeCompile = (sh) => {
      sh.vertexShader = sh.vertexShader.replace(
        "#include <project_vertex>",
        "#include <project_vertex>\n mvPosition.xyz += normalize(-mvPosition.xyz) * 1.5;\n gl_Position = projectionMatrix * mvPosition;",
      );
    };
    return m;
  }
  let nozzle: THREE.Group | undefined;

  /** Model dyszy: stożek z końcówką w punkcie (0,0,0), oś w górę. */
  function makeNozzle(): THREE.Group {
    const g = new THREE.Group();
    const mat = new THREE.MeshStandardMaterial({ color: "#c9ced6", metalness: 0.6, roughness: 0.35, emissive: "#3a3f48" });
    const tip = new THREE.Mesh(new THREE.ConeGeometry(1.2, 3, 24), mat);
    tip.rotation.x = -Math.PI / 2; // wierzchołek stożka w dół
    tip.position.z = 1.5;
    const body = new THREE.Mesh(new THREE.CylinderGeometry(3, 3, 6, 6), mat);
    body.rotation.x = Math.PI / 2;
    body.position.z = 6;
    const dot = new THREE.Mesh(new THREE.SphereGeometry(0.35, 12, 8), new THREE.MeshBasicMaterial({ color: "#ffffff" }));
    g.add(tip, body, dot);
    g.renderOrder = 10;
    return g;
  }

  function css(name: string): string {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || "#888";
  }

  function dispose(o: THREE.Object3D) {
    o.traverse((c) => {
      const m = c as THREE.Mesh;
      m.geometry?.dispose();
      const mat = m.material as THREE.Material | THREE.Material[] | undefined;
      if (Array.isArray(mat)) mat.forEach((x) => x.dispose());
      else mat?.dispose();
    });
  }

  // ---------- stół ----------
  function buildBed() {
    if (!scene) return;
    if (bedGroup) {
      scene.remove(bedGroup);
      dispose(bedGroup);
    }
    const g = new THREE.Group();
    const round = bed.shape === "circle";
    const [cx, cy] = round || bed.centered ? [0, 0] : [bed.x / 2, bed.y / 2];
    const plate = new THREE.Mesh(
      round ? new THREE.CircleGeometry(bed.x / 2, 96) : new THREE.PlaneGeometry(bed.x, bed.y),
      // Przesunięcie głębi: płyta zawsze „za” siatką. Sama różnica 0.03 mm w Z przy
      // zakresie kamery 1–20000 mm dawała z-fighting – siatka znikała i wracała.
      new THREE.MeshStandardMaterial({
        color: css("--bed"),
        roughness: 0.9,
        polygonOffset: true,
        polygonOffsetFactor: 2,
        polygonOffsetUnits: 2,
      }),
    );
    plate.position.set(cx, cy, -0.01);
    plate.name = "bed";
    g.add(plate);

    const minor: number[] = [];
    const major: number[] = [];
    const ry = round ? bed.x / 2 : bed.y / 2;
    const [x0, y0, x1, y1] = [cx - bed.x / 2, cy - ry, cx + bed.x / 2, cy + ry];
    for (let x = Math.ceil(x0 / 10) * 10; x <= x1 + 1e-6; x += 10) (x % 50 === 0 ? major : minor).push(x, y0, 0.02, x, y1, 0.02);
    for (let y = Math.ceil(y0 / 10) * 10; y <= y1 + 1e-6; y += 10) (y % 50 === 0 ? major : minor).push(x0, y, 0.02, x1, y, 0.02);
    for (const [pts, color] of [
      [minor, css("--grid-minor")],
      [major, css("--grid-major")],
    ] as const) {
      const geom = new THREE.BufferGeometry();
      geom.setAttribute("position", new THREE.Float32BufferAttribute(pts, 3));
      g.add(new THREE.LineSegments(geom, new THREE.LineBasicMaterial({ color })));
    }
    const vol = new THREE.LineSegments(
      round
        ? new THREE.EdgesGeometry(new THREE.CylinderGeometry(bed.x / 2, bed.x / 2, bed.h, 64, 1, true), 30)
        : new THREE.EdgesGeometry(new THREE.BoxGeometry(bed.x, bed.y, bed.h)),
      new THREE.LineBasicMaterial({ color: css("--volume"), transparent: true, opacity: 0.45 }),
    );
    if (round) vol.rotation.x = Math.PI / 2;
    vol.position.set(cx, cy, bed.h / 2);
    g.add(vol);
    const axes = new THREE.AxesHelper(Math.min(bed.x, bed.y) * 0.12);
    axes.position.set(x0, y0, 0.05);
    g.add(axes);
    scene.add(g);
    bedGroup = g;
  }

  export function setView(name: "iso" | "top" | "front" | "fit") {
    if (!camera || !orbit) return;
    const round = bed.shape === "circle";
    const [cx, cy] = round || bed.centered ? [0, 0] : [bed.x / 2, bed.y / 2];
    const span = Math.max(bed.x, bed.y, bed.h);
    orbit.target.set(cx, cy, name === "top" ? 0 : bed.h * 0.15);
    if (name === "top") camera.position.set(cx, cy - 0.001, span * 2.2);
    else if (name === "front") camera.position.set(cx, cy - span * 2.1, bed.h * 0.4);
    else camera.position.set(cx - span * 0.35, cy - span * 1.9, span * 1.3);
    orbit.update();
  }

  // ---------- obiekty ----------
  function syncObjects() {
    if (!scene) return;
    const ids = new Set(objects.map((o) => o.id));
    for (const [id, m] of meshes) {
      if (!ids.has(id)) {
        if (gizmo?.object === m) gizmo.detach();
        scene.remove(m);
        dispose(m);
        meshes.delete(id);
      }
    }
    for (const o of objects) {
      let m = meshes.get(o.id);
      if (!m) {
        const geom = new THREE.BufferGeometry();
        geom.setAttribute("position", new THREE.BufferAttribute(o.positions, 3));
        geom.computeVertexNormals();
        m = new THREE.Mesh(geom, new THREE.MeshStandardMaterial({ roughness: 0.55, metalness: 0.05 }));
        m.userData.id = o.id;
        scene.add(m);
        meshes.set(o.id, m);
      }
      const pl = placement(o);
      pl.matrix.decompose(m.position, m.quaternion, m.scale);
      const mat = m.material as THREE.MeshStandardMaterial;
      const sel = selected.includes(o.id);
      const ok = fitsBed(pl, bed);
      const k = Math.max(0, Math.round(Number(o.changes?.extruder ?? 1)) - 1);
      const col = filamentColor(modelColors[k] ?? modelColors[0] ?? "");
      mat.color.set(ok ? (col ?? css("--model")) : css("--model-bad"));
      mat.emissive.set(sel ? css("--model-selected") : "#000000");
      mat.emissiveIntensity = sel ? 0.35 : 0;
      m.visible = mode === "prepare";
      if (stroke?.id !== o.id) syncOverlay(o, m);
    }
    attachGizmo();
    if (renderer) renderer.domElement.style.cursor = tool === "paint" && mode === "prepare" ? "crosshair" : "";
    if (ring && (tool !== "paint" || mode !== "prepare")) ring.visible = false;
  }

  // ---------- malowanie ----------
  /** Środki trójkątów (x,y,z) i promienie kul je obejmujących w układzie obiektu – raz dla siatki. */
  const boundsCache = new WeakMap<Float32Array, { c: Float32Array; r: Float32Array }>();
  function boundsOf(p: Float32Array): { c: Float32Array; r: Float32Array } {
    let b = boundsCache.get(p);
    if (b) return b;
    const n = p.length / 9;
    const c = new Float32Array(n * 3);
    const r = new Float32Array(n);
    for (let i = 0; i < n; i++) {
      for (let k = 0; k < 3; k++) c[i * 3 + k] = (p[i * 9 + k] + p[i * 9 + 3 + k] + p[i * 9 + 6 + k]) / 3;
      let m = 0;
      for (let v = 0; v < 3; v++) {
        const dx = p[i * 9 + v * 3] - c[i * 3], dy = p[i * 9 + v * 3 + 1] - c[i * 3 + 1], dz = p[i * 9 + v * 3 + 2] - c[i * 3 + 2];
        m = Math.max(m, dx * dx + dy * dy + dz * dz);
      }
      r[i] = Math.sqrt(m);
    }
    b = { c, r };
    boundsCache.set(p, b);
    return b;
  }

  type PaintState = { seam: PaintChannel; support: PaintChannel };

  /** Trójkąty kanału (całe i liście podzielonych) z kolorem zależnym od stanu. */
  function channelTris(p: Float32Array, ch: PaintChannel, color: (s: number) => THREE.Color, pos: number[], col: number[]) {
    const n = Math.min(ch.whole.length, p.length / 9);
    const push = (t: ArrayLike<number>, s: number) => {
      const c = color(s);
      for (let k = 0; k < 9; k++) pos.push(t[k]);
      for (let k = 0; k < 3; k++) col.push(c.r, c.g, c.b);
    };
    for (let i = 0; i < n; i++) if (ch.whole[i]) push(p.subarray(i * 9, i * 9 + 9), ch.whole[i]);
    for (const [i, t] of ch.split) {
      if (i < n) forEachLeaf(t, p.subarray(i * 9, i * 9 + 9), (tri, s) => s && push(tri, s));
    }
  }

  /** Nakładka z pomalowanymi (pod)trójkątami jako dziecko siatki obiektu (dziedziczy położenie). */
  function syncOverlay(o: PlateObject, m: THREE.Mesh, paint: PaintState | undefined = o.paint) {
    const key = paint ? `${(paint as ObjectPaint).rev ?? "stroke"}:${paintMode === "seam"}` : "";
    let ov = m.children.find((c) => c.userData.paintOverlay);
    if (ov && ov.userData.key === key && key && !key.startsWith("stroke")) return;
    if (ov) {
      m.remove(ov);
      dispose(ov);
      ov = undefined;
    }
    if (!paint) return;
    const colors = {
      seam: new THREE.Color(css("--paint-seam")),
      on: new THREE.Color(css("--paint-enforce")),
      off: new THREE.Color(css("--paint-block")),
    };
    const seamColor = (s: number) => (s === PAINT_ON ? colors.seam : colors.off);
    const supportColor = (s: number) => (s === PAINT_OFF ? colors.off : colors.on);
    // Szew na wierzchu w trybie szwu, w pozostałych – podpory.
    const seamFirst = paintMode === "seam";
    const layers: [PaintChannel, (s: number) => THREE.Color][] = seamFirst
      ? [
          [paint.support, supportColor],
          [paint.seam, seamColor],
        ]
      : [
          [paint.seam, seamColor],
          [paint.support, supportColor],
        ];
    const group = new THREE.Group();
    layers.forEach(([ch, color], layer) => {
      const pos: number[] = [];
      const col: number[] = [];
      channelTris(o.positions, ch, color, pos, col);
      if (!pos.length) return;
      const geom = new THREE.BufferGeometry();
      geom.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
      geom.setAttribute("color", new THREE.Float32BufferAttribute(col, 3));
      geom.computeVertexNormals();
      const off = -2 - layer * 2;
      const mesh = new THREE.Mesh(
        geom,
        new THREE.MeshLambertMaterial({ vertexColors: true, polygonOffset: true, polygonOffsetFactor: off, polygonOffsetUnits: off }),
      );
      mesh.raycast = () => {};
      mesh.renderOrder = layer;
      group.add(mesh);
    });
    if (!group.children.length) return;
    group.userData = { paintOverlay: true, key };
    m.add(group);
  }

  /** Pociągnięcie pędzlem: kopie kanałów obiektu (zatwierdzane przy puszczeniu przycisku). */
  let stroke: ({ id: number; erase: boolean; changed: boolean; mode: typeof paintMode } & PaintState) | null = null;
  let ring: THREE.Mesh | undefined;
  let hoverFrame = 0;

  /** Kanały i stany, które ustawia pędzel w bieżącym trybie. */
  function brushTargets(s: PaintState & { erase: boolean; mode: typeof paintMode }): [PaintChannel, number][] {
    // Tryb z początku pociągnięcia: tylko jego kanały są skopiowane (reszta współdzielona).
    const paintMode = s.mode;
    if (s.erase) {
      const out: [PaintChannel, number][] = [];
      if (paintMode === "seam" || paintMode === "erase") out.push([s.seam, PAINT_NONE]);
      if (paintMode !== "seam") out.push([s.support, PAINT_NONE]);
      return out;
    }
    if (paintMode === "seam") return [[s.seam, PAINT_ON]];
    if (paintMode === "enforce") return [[s.support, PAINT_ON]];
    if (paintMode === "block") return [[s.support, PAINT_OFF]];
    return [
      [s.seam, PAINT_NONE],
      [s.support, PAINT_NONE],
    ];
  }

  let overlayFrame = 0;
  /** Przebudowa nakładki malowania najwyżej raz na klatkę (pełny przebieg po trójkątach jest kosztowny). */
  function scheduleOverlay(o: PlateObject, m: THREE.Mesh) {
    if (overlayFrame) return;
    overlayFrame = requestAnimationFrame(() => {
      overlayFrame = 0;
      if (stroke && stroke.id === o.id) syncOverlay(o, m, stroke);
    });
  }

  function applyBrush(hit: THREE.Intersection) {
    if (!stroke || hit.faceIndex == null) return;
    const o = objects.find((x) => x.id === stroke!.id);
    const m = meshes.get(stroke.id);
    if (!o || !m) return;
    const targets = brushTargets(stroke);
    if (brush <= 0) {
      // Pędzel 0: cały trójkąt pod kursorem.
      for (const [ch, state] of targets) {
        if (getNode(ch, hit.faceIndex) === state) continue;
        setNode(ch, hit.faceIndex, state);
        stroke.changed = true;
      }
      scheduleOverlay(o, m);
      return;
    }
    const p = o.positions;
    const { c, r } = boundsOf(p);
    const local = hit.point.clone().applyMatrix4(m.matrixWorld.clone().invert());
    const sc = [Math.abs(m.scale.x), Math.abs(m.scale.y), Math.abs(m.scale.z)];
    const smin = Math.max(1e-6, Math.min(...sc));
    const smax = Math.max(...sc);
    const e = m.matrixWorld.elements;
    const centre = [hit.point.x, hit.point.y, hit.point.z];
    const r2 = brush * brush;
    // Brzeg pędzla dzielony do kawałków o bokach ≤ 1/3 promienia (w mm stołu).
    const limit = Math.max(0.05, brush / 3);
    const tw = new Float64Array(9);
    for (let i = 0; i < r.length; i++) {
      const dx = c[i * 3] - local.x, dy = c[i * 3 + 1] - local.y, dz = c[i * 3 + 2] - local.z;
      // Szybkie odrzucenie: kula obejmująca trójkąt (w układzie obiektu) daleko od pędzla.
      if (smin * Math.sqrt(dx * dx + dy * dy + dz * dz) > brush + smax * r[i]) continue;
      for (let v = 0; v < 3; v++) {
        const x = p[i * 9 + v * 3], y = p[i * 9 + v * 3 + 1], z = p[i * 9 + v * 3 + 2];
        tw[v * 3] = e[0] * x + e[4] * y + e[8] * z + e[12];
        tw[v * 3 + 1] = e[1] * x + e[5] * y + e[9] * z + e[13];
        tw[v * 3 + 2] = e[2] * x + e[6] * y + e[10] * z + e[14];
      }
      for (const [ch, state] of targets) {
        const before = getNode(ch, i);
        const after = paintSphere(before, tw, centre, r2, state, limit);
        if (after === before) continue;
        setNode(ch, i, after);
        stroke.changed = true;
      }
    }
    scheduleOverlay(o, m);
  }

  /** Okrąg pędzla na powierzchni modelu pod kursorem. */
  function showRing(hit: THREE.Intersection | undefined) {
    if (!scene) return;
    if (!ring) {
      ring = new THREE.Mesh(
        new THREE.RingGeometry(0.88, 1, 48),
        new THREE.MeshBasicMaterial({ color: css("--accent"), transparent: true, opacity: 0.9, depthTest: false, side: THREE.DoubleSide }),
      );
      ring.renderOrder = 20;
      ring.raycast = () => {};
      scene.add(ring);
    }
    ring.visible = !!hit?.face;
    if (!hit?.face) return;
    const n = hit.face.normal.clone().transformDirection(hit.object.matrixWorld).normalize();
    ring.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), n);
    ring.position.copy(hit.point).addScaledVector(n, 0.05);
    ring.scale.setScalar(Math.max(brush, 0.4));
  }

  function attachGizmo() {
    if (!gizmo) return;
    const one = selected.length === 1 ? meshes.get(selected[0]) : undefined;
    const t = tool === "move" ? "translate" : tool === "rotate" ? "rotate" : tool === "scale" ? "scale" : null;
    if (mode !== "prepare" || !one || !t) {
      gizmo.detach();
      return;
    }
    gizmo.setMode(t);
    gizmo.setSpace(t === "scale" ? "local" : "world");
    gizmo.showZ = t !== "translate";
    if (gizmo.object !== one) gizmo.attach(one);
  }

  function commitGizmo() {
    const m = gizmo?.object as THREE.Mesh | undefined;
    if (!m) return;
    const id = m.userData.id as number;
    const o = objects.find((x) => x.id === id);
    if (!o) return;
    const before = placement(o);
    const bp = new THREE.Vector3(), bq = new THREE.Quaternion(), bs = new THREE.Vector3();
    before.matrix.decompose(bp, bq, bs);
    if (gizmo!.mode === "translate") {
      onchange(id, { x: o.x + (m.position.x - bp.x), y: o.y + (m.position.y - bp.y) });
    } else if (gizmo!.mode === "rotate") {
      const e = new THREE.Euler().setFromQuaternion(m.quaternion, "XYZ");
      onchange(id, { rot: [e.x, e.y, e.z].map((r) => round(THREE.MathUtils.radToDeg(r), 2)) as [number, number, number] });
    } else {
      onchange(id, { scale: [m.scale.x, m.scale.y, m.scale.z].map((s) => Math.max(0.001, round(s, 4))) as [number, number, number] });
    }
  }

  function round(v: number, d: number) {
    const k = 10 ** d;
    return Math.round(v * k) / k;
  }

  // ---------- wpadanie warstw z góry ----------
  /** Warstwa w trakcie opadania: własna geometria (te same bufory, inny zakres rysowania). */
  type Falling = { layer: number; t0: number; mesh: THREE.Mesh };
  let falling: Falling[] = [];
  let shownHi = -1;
  const DROP_MS = 480;
  const DROP_MM = 6;

  /** Nieużywane siatki opadających warstw. Ich geometrie współdzielą bufory z główną siatką
   *  podglądu, więc nie są zwalniane osobno (dispose usunąłby bufory głównej siatki z GPU). */
  let fallPool: THREE.Mesh[] = [];

  function dropFalling(f: Falling) {
    scene?.remove(f.mesh);
    fallPool.push(f.mesh);
  }

  /** Usuwa opadające warstwy; `forget` – także pulę (nowa geometria podglądu). */
  function clearFalling(forget = false) {
    for (const f of falling) dropFalling(f);
    falling = [];
    if (forget) {
      for (const m of fallPool) (m.material as THREE.Material).dispose();
      fallPool = [];
    }
  }

  function startFalling(layer: number) {
    if (!preview || !scene) return;
    let mesh = fallPool.pop();
    if (!mesh) {
      const g = new THREE.BufferGeometry();
      for (const [name, attr] of Object.entries(preview.mesh.attributes)) g.setAttribute(name, attr);
      if (preview.mesh.index) g.setIndex(preview.mesh.index);
      const mat = new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide, transparent: true, opacity: 0 });
      mesh = new THREE.Mesh(g, mat);
      mesh.frustumCulled = false;
    }
    mesh.geometry.setDrawRange(preview.layerStart[layer], Math.max(0, preview.layerEnd[layer] - preview.layerStart[layer]));
    (mesh.material as THREE.MeshLambertMaterial).opacity = 0;
    mesh.position.z = DROP_MM;
    scene.add(mesh);
    falling.push({ layer, t0: performance.now(), mesh });
  }

  /** Klatka animacji: opadanie i pojawianie się; skończone warstwy wracają do głównej siatki. */
  function stepFalling(now: number) {
    if (!falling.length) return;
    let done = false;
    for (const f of falling) {
      const k = Math.min(1, (now - f.t0) / DROP_MS);
      const e = 1 - (1 - k) ** 3;
      f.mesh.position.z = DROP_MM * (1 - e);
      (f.mesh.material as THREE.MeshLambertMaterial).opacity = e;
      if (k >= 1) done = true;
    }
    if (done) {
      const keep: Falling[] = [];
      for (const f of falling) {
        if (now - f.t0 >= DROP_MS) dropFalling(f);
        else keep.push(f);
      }
      falling = keep;
      syncPreview();
    }
  }

  // ---------- podgląd ----------
  function syncPreview() {
    if (!scene) return;
    if (previewMesh?.geometry !== preview?.mesh) {
      clearFalling(true);
      shownHi = -1;
      for (const o of [previewMesh, travelLines, seamDots, retractDots]) {
        if (o) {
          scene.remove(o);
          (o.material as THREE.PointsMaterial).map?.dispose();
          (o.material as THREE.Material).dispose();
        }
      }
      previewMesh = travelLines = undefined;
      seamDots = retractDots = undefined;
      if (preview) {
        previewMesh = new THREE.Mesh(preview.mesh, new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide }));
        previewMesh.frustumCulled = false;
        travelLines = new THREE.LineSegments(preview.travel, new THREE.LineBasicMaterial({ color: "#59c2ff", transparent: true, opacity: 0.6 }));
        travelLines.frustumCulled = false;
        seamDots = new THREE.Points(preview.seams.points, dotMaterial("#ffffff"));
        retractDots = new THREE.Points(preview.retracts.points, dotMaterial("#ff3d9a"));
        for (const d of [seamDots, retractDots]) {
          d.frustumCulled = false;
          d.renderOrder = 2;
        }
        scene.add(previewMesh, travelLines, seamDots, retractDots);
      }
    }
    if (!preview || !previewMesh || !travelLines) {
      if (nozzle) nozzle.visible = false;
      return;
    }
    const n = preview.layerStart.length;
    const lo = Math.max(0, Math.min(layerLo, n - 1));
    const hi = Math.max(lo, Math.min(layerHi, n - 1));
    // Warstwy odsłonięte w trakcie animacji wpadają z góry; zakres powyżej nich zostaje,
    // a obniżenie zakresu (ruch suwaka) usuwa opadające warstwy nad nim.
    if (mode === "preview" && dropIn && shownHi >= 0 && hi > shownHi && hi - shownHi < 400) {
      for (let l = shownHi + 1; l <= hi; l++) if (l >= lo) startFalling(l);
    }
    if (falling.some((f) => f.layer > hi || f.layer < lo) || mode !== "preview") {
      const keep: Falling[] = [];
      for (const f of falling) {
        if (f.layer > hi || f.layer < lo || mode !== "preview") dropFalling(f);
        else keep.push(f);
      }
      falling = keep;
    }
    shownHi = hi;
    // Główna siatka kończy się pod najniższą opadającą warstwą.
    const top = falling.length ? Math.max(lo - 1, Math.min(...falling.map((f) => f.layer)) - 1) : hi;
    const ends = preview.pathEnds[hi];
    const end =
      top < hi
        ? top < lo
          ? preview.layerStart[lo]
          : preview.layerEnd[top]
        : move >= 0 && move < ends.length
          ? move === 0
            ? preview.layerStart[hi]
            : ends[move - 1]
          : preview.layerEnd[hi];
    previewMesh.geometry.setDrawRange(preview.layerStart[lo], Math.max(0, end - preview.layerStart[lo]));
    travelLines.geometry.setDrawRange(preview.travelStart[lo], Math.max(0, preview.travelEnd[hi] - preview.travelStart[lo]));
    previewMesh.visible = mode === "preview";
    travelLines.visible = mode === "preview" && showTravel;
    for (const [dots, m, on] of [
      [seamDots, preview.seams, showSeams],
      [retractDots, preview.retracts, showRetracts],
    ] as const) {
      if (!dots) continue;
      dots.geometry.setDrawRange(m.start[lo], Math.max(0, m.end[hi] - m.start[lo]));
      dots.visible = mode === "preview" && on;
    }
    if (!nozzle) {
      nozzle = makeNozzle();
      scene.add(nozzle);
    }
    const at = nozzleAt(preview, hi, move);
    nozzle.visible = mode === "preview" && !!at;
    if (at) nozzle.position.set(at.x, at.y, at.z);
  }

  // ---------- wskazywanie myszą ----------
  const raycaster = new THREE.Raycaster();
  let downAt: [number, number] | null = null;

  function pick(ev: PointerEvent): THREE.Intersection | undefined {
    if (!camera || !renderer) return;
    const r = renderer.domElement.getBoundingClientRect();
    const ndc = new THREE.Vector2(((ev.clientX - r.left) / r.width) * 2 - 1, -((ev.clientY - r.top) / r.height) * 2 + 1);
    raycaster.setFromCamera(ndc, camera);
    return raycaster.intersectObjects([...meshes.values()].filter((m) => m.visible), false)[0];
  }

  function onPointerDown(ev: PointerEvent) {
    downAt = ev.button === 0 ? [ev.clientX, ev.clientY] : null;
    if (tool !== "paint" || mode !== "prepare" || ev.button !== 0) return;
    const hit = pick(ev);
    const id = hit ? (hit.object.userData.id as number) : null;
    const o = id !== null ? objects.find((x) => x.id === id) : undefined;
    if (!hit || !o) return;
    // Pociągnięcie na modelu zamiast obracania widoku.
    const n = o.positions.length / 9;
    // Kopia tylko kanałów, które ten tryb pędzla zmienia; pozostały jest współdzielony z poprzednim
    // stanem (kanały są niezmienne) – historia cofania nie trzyma podwójnych kopii.
    const erase = ev.shiftKey;
    const touchSeam = paintMode === "seam" || paintMode === "erase";
    const touchSupport = paintMode !== "seam";
    const keep = (c: PaintChannel | undefined, touch: boolean) => (touch || !c ? copyChannel(c, n) : c);
    stroke = {
      id: o.id,
      seam: keep(o.paint?.seam, touchSeam),
      support: keep(o.paint?.support, touchSupport),
      erase,
      changed: false,
      mode: paintMode,
    };
    if (orbit) orbit.enabled = false;
    renderer?.domElement.setPointerCapture(ev.pointerId);
    applyBrush(hit);
  }

  function onPointerMove(ev: PointerEvent) {
    if (tool !== "paint" || mode !== "prepare") return;
    if (hoverFrame) return;
    // Raz na klatkę – trafianie w dużą siatkę jest kosztowne.
    hoverFrame = requestAnimationFrame(() => {
      hoverFrame = 0;
      const hit = pick(ev);
      const onStroke = stroke && hit && hit.object.userData.id === stroke.id ? hit : undefined;
      showRing(stroke ? onStroke : hit);
      if (onStroke) applyBrush(onStroke);
    });
  }

  function onPointerUp(ev: PointerEvent) {
    if (stroke) {
      const s = stroke;
      stroke = null;
      downAt = null;
      if (orbit) orbit.enabled = true;
      onselect(s.id, false);
      if (!s.changed) return;
      const p = newPaint(s.seam, s.support);
      const c = paintCount(p);
      const paint = c.seam + c.support ? p : undefined;
      if (onpaint) onpaint(s.id, paint);
      else onchange(s.id, { paint });
      return;
    }
    if (!downAt || mode !== "prepare") return;
    const moved = Math.hypot(ev.clientX - downAt[0], ev.clientY - downAt[1]);
    downAt = null;
    if (moved > 4 || gizmo?.dragging || gizmo?.axis) return;
    const hit = pick(ev);
    const id = hit ? (hit.object.userData.id as number) : null;
    if (tool === "layflat" && hit && hit.face && id !== null) {
      // Wskazana ściana staje się podstawą: jej normalna obraca się w dół.
      const m = hit.object as THREE.Mesh;
      const n = hit.face.normal.clone().transformDirection(m.matrixWorld).normalize();
      const q = new THREE.Quaternion().setFromUnitVectors(n, new THREE.Vector3(0, 0, -1)).multiply(m.quaternion);
      const e = new THREE.Euler().setFromQuaternion(q, "XYZ");
      onchange(id, { rot: [e.x, e.y, e.z].map((r) => round(THREE.MathUtils.radToDeg(r), 2)) as [number, number, number] });
      onselect(id, false);
      return;
    }
    onselect(id, ev.shiftKey || ev.ctrlKey);
  }

  // ---------- cykl życia ----------
  $effect(() => {
    // Przezroczyste tło: poświatę pod stołem rysuje CSS kontenera.
    renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    renderer.setPixelRatio(window.devicePixelRatio);
    host.appendChild(renderer.domElement);
    scene = new THREE.Scene();
    scene.background = null;
    scene.add(new THREE.HemisphereLight(0xffffff, 0x3a3f48, 2.0));
    const sun = new THREE.DirectionalLight(0xffffff, 1.4);
    sun.position.set(0.6, -1, 1.6);
    scene.add(sun);
    const back = new THREE.DirectionalLight(0xffffff, 0.5);
    back.position.set(-0.8, 1, 0.6);
    scene.add(back);

    camera = new THREE.PerspectiveCamera(38, 1, 1, 20000);
    camera.up.set(0, 0, 1);
    orbit = new OrbitControls(camera, renderer.domElement);
    orbit.enableDamping = true;
    orbit.dampingFactor = 0.15;
    orbit.screenSpacePanning = true;

    gizmo = new TransformControls(camera, renderer.domElement);
    gizmo.setSize(0.8);
    gizmo.addEventListener("dragging-changed", (e) => {
      orbit!.enabled = !e.value;
      if (!e.value) commitGizmo();
    });
    scene.add(gizmo.getHelper());

    const el = renderer.domElement;
    el.addEventListener("pointerdown", onPointerDown);
    el.addEventListener("pointermove", onPointerMove);
    el.addEventListener("pointerup", onPointerUp);
    el.addEventListener("pointerleave", () => ring && (ring.visible = false));

    const resize = () => {
      const { clientWidth: w, clientHeight: h } = host;
      if (!w || !h || !renderer || !camera) return;
      // Bez ustawiania stylu: płótno ma 100% rozmiaru kontenera z CSS.
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      // setSize czyści płótno – rysujemy od razu, inaczej przy zmianie rozmiaru okna
      // stół i siatka migają (pusta klatka do następnego requestAnimationFrame).
      if (scene) renderer.render(scene, camera);
    };
    const ro = new ResizeObserver(resize);
    ro.observe(host);
    resize();
    untrack(() => {
      buildBed();
      setView("iso");
    });

    let frame = 0;
    const loop = () => {
      frame = requestAnimationFrame(loop);
      orbit?.update();
      stepFalling(performance.now());
      if (renderer && scene && camera) renderer.render(scene, camera);
    };
    loop();
    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      el.removeEventListener("pointerdown", onPointerDown);
      el.removeEventListener("pointermove", onPointerMove);
      el.removeEventListener("pointerup", onPointerUp);
      cancelAnimationFrame(hoverFrame);
      clearFalling(true);
      gizmo?.dispose();
      orbit?.dispose();
      for (const m of meshes.values()) dispose(m);
      if (ring) dispose(ring);
      meshes.clear();
      renderer?.dispose();
      renderer?.domElement.remove();
    };
  });

  let lastBedKey = "";
  $effect(() => {
    const key = `${bed.shape},${bed.x},${bed.y},${bed.h},${bed.centered}`;
    buildBed();
    if (lastBedKey && key !== lastBedKey) setView("iso");
    lastBedKey = key;
  });

  $effect(() => {
    void [objects, selected, mode, tool, bed, paintMode];
    syncObjects();
  });

  $effect(() => {
    void [preview, layerLo, layerHi, move, showTravel, showSeams, showRetracts, mode];
    syncPreview();
  });
</script>

<div class="view" bind:this={host}></div>

<style>
  .view {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }
  .view :global(canvas) {
    display: block;
    width: 100%;
    height: 100%;
    outline: none;
  }
</style>
