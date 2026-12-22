<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Widok 3D: stoły płyt, obiekty z uchwytami (przesuń / obróć / skaluj / połóż na ścianie),
     malowanie szwu i podpór na modelu oraz podgląd ścieżek po cięciu. Z do góry, jednostki: mm.
     Płyty leżą w siatce jak w OrcaSlicer; obiekt i podgląd są przesunięte o położenie swojej płyty. -->
<script lang="ts">
  import * as THREE from "three";
  import { untrack } from "svelte";
  import type { Snippet } from "svelte";
  import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
  import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
  import type { Bed, ObjectPaint, PaintChannel, PlateObject } from "./scene";
  import { bedRect, copyChannel, fitsBed, getNode, newPaint, paintCount, placement, setNode, PAINT_NONE, PAINT_OFF, PAINT_ON } from "./scene";
  import { dropOnPlate, plateOrigin } from "./plates";
  import { forEachLeaf, paintSphere, smartFill, triangleNeighbors } from "./paint";
  import { heightColor } from "./layerProfile";
  import type { PreviewGeometry } from "./preview";
  import { nozzleAt } from "./preview";
  import type { Rect, ZoneLayout } from "./imex";

  export type Tool = "select" | "move" | "rotate" | "scale" | "layflat" | "paint";
  /** Tryb pędzla: szew, wymuszenie podpór, blokada podpór, gumka. */
  export type PaintMode = "seam" | "enforce" | "block" | "erase" | "color";
  /** Narzędzie malowania kolorów: pędzel albo wypełnienie powierzchni do kąta. */
  export type ColorTool = "brush" | "fill";
  export type ObjectChange = Partial<Pick<PlateObject, "x" | "y" | "rot" | "scale" | "changes" | "ranges" | "paint" | "layer_profile" | "plate">>;
  /** Kolorowanie obiektu wg wysokości warstwy (edytor zmiennej wysokości warstw): próbki co `step` mm od dołu. */
  export type LayerColors = { id: number; step: number; h: Float64Array; min: number; max: number };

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
    onselect: (id: number | null, additive: boolean) => void;
    onwebglerror: () => void;
    onchange: (id: number, change: ObjectChange) => void;
    /** Zakończone pociągnięcie pędzlem: nowe malowanie obiektu (jeden krok cofania). */
    onpaint?: (id: number, paint: ObjectPaint | undefined) => void;
    /** Kolor filamentu (`#RRGGBB`, także z kanałem alfa); pusty = kolor motywu. */
    /** Kolor każdego filamentu (indeks = numer filamentu − 1). */
    modelColors?: string[];
    /** Narzędzie „Maluj”: tryb i promień pędzla [mm] (0 = jeden trójkąt). */
    paintMode?: PaintMode;
    brush?: number;
    /** Malowanie kolorów: numer filamentu (1 = pierwszy, 0 = gumka), narzędzie i kąt wypełnienia [°]. */
    paintColor?: number;
    colorTool?: ColorTool;
    fillAngle?: number;
    /** Obiekt pokolorowany wg wysokości warstw (null = zwykły kolor). */
    layerColors?: LayerColors | null;
    /** Liczba płyt i płyta aktywna (cięcie, podgląd, kamera). */
    plateCount?: number;
    activePlate?: number;
    /** Kliknięcie w pusty stół płyty. */
    onplate?: (index: number) => void;
    /** Nagłówek płyty (nazwa i przyciski) przy tylnym lewym rogu jej stołu. */
    plateHeader?: Snippet<[number]>;
    /** IDEX/IQEX w trybie kopii / lustra: strefy stołu i kopie wydruku drugiej głowicy. */
    imexZones?: ZoneLayout | null;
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
    onselect,
    onwebglerror,
    onchange,
    onpaint,
    modelColors = [],
    paintMode = "seam",
    brush = 2,
    paintColor = 1,
    colorTool = "brush",
    fillAngle = 30,
    layerColors = null,
    plateCount = 1,
    activePlate = 0,
    onplate,
    plateHeader,
    imexZones = null,
  }: Props = $props();

  const rect = $derived(bedRect(bed));
  /** Przesunięcie stołu każdej płyty względem pierwszej. */
  const origins = $derived(Array.from({ length: Math.max(1, plateCount) }, (_, i) => plateOrigin(i, plateCount, rect)));
  const originOf = (plate: number | undefined) => origins[plate ?? 0] ?? { x: 0, y: 0 };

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
  /** Kopie / odbicia podglądu drukowane przez drugą głowicę IDEX (ta sama geometria). */
  let ghostMeshes: THREE.Mesh[] = [];
  let ghostKey = "";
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
      else {
        (mat as THREE.ShaderMaterial | undefined)?.uniforms?.map?.value?.dispose?.();
        mat?.dispose();
      }
    });
  }

  // ---------- stoły płyt ----------
  /** Płaszczyzny stołów (do wskazania płyty kliknięciem). */
  let bedMeshes: THREE.Mesh[] = [];
  function buildBed() {
    if (!scene) return;
    if (bedGroup) {
      scene.remove(bedGroup);
      dispose(bedGroup);
    }
    const all = new THREE.Group();
    bedMeshes = [];
    origins.forEach((off, index) => {
      const g = new THREE.Group();
      g.position.set(off.x, off.y, 0);
      const active = index === activePlate;
      buildPlate(g, active, index);
      all.add(g);
    });
    scene.add(all);
    bedGroup = all;
  }

  /** Stół jednej płyty (w układzie płyty); aktywna ma obwódkę, obszar roboczy i osie. */
  function buildPlate(g: THREE.Group, active: boolean, index: number) {
    const round = bed.shape === "circle";
    const [cx, cy] = round || bed.centered ? [0, 0] : [bed.x / 2, bed.y / 2];
    const color = new THREE.Color(css("--bed"));
    if (!active && origins.length > 1) color.multiplyScalar(0.82);
    const plate = new THREE.Mesh(
      round ? new THREE.CircleGeometry(bed.x / 2, 96) : new THREE.PlaneGeometry(bed.x, bed.y),
      // Przesunięcie głębi: płyta zawsze „za” siatką. Sama różnica 0.03 mm w Z przy
      // zakresie kamery 1–20000 mm dawała z-fighting – siatka znikała i wracała.
      new THREE.MeshStandardMaterial({
        color,
        roughness: 0.9,
        polygonOffset: true,
        polygonOffsetFactor: 2,
        polygonOffsetUnits: 2,
      }),
    );
    plate.position.set(cx, cy, -0.01);
    plate.name = "bed";
    plate.userData.plate = index;
    g.add(plate);
    bedMeshes.push(plate);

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
    if (active && origins.length > 1) {
      // Obwódka aktywnej płyty.
      const edge = round
        ? new THREE.EdgesGeometry(new THREE.CircleGeometry(bed.x / 2, 96))
        : new THREE.EdgesGeometry(new THREE.PlaneGeometry(bed.x, bed.y));
      const outline = new THREE.LineSegments(edge, new THREE.LineBasicMaterial({ color: css("--accent") }));
      outline.position.set(cx, cy, 0.04);
      g.add(outline);
    }
    if (!active) return;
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
    if (imexZones) buildImexZones(g, imexZones);
  }

  /** Strefy IDEX/IQEX na stole: strefy drugiej głowicy przyciemnione, pas kolizji karetek
   *  czerwony, margines bursztynowy, strefa głównej głowicy obwiedziona (jak Orca). */
  function buildImexZones(g: THREE.Group, z: ZoneLayout) {
    const fill = (r: Rect, color: string, opacity: number) => {
      const m = new THREE.Mesh(
        new THREE.PlaneGeometry(r[2] - r[0], r[3] - r[1]),
        new THREE.MeshBasicMaterial({ color, transparent: true, opacity, depthWrite: false }),
      );
      m.position.set((r[0] + r[2]) / 2, (r[1] + r[3]) / 2, 0.03);
      m.renderOrder = 1;
      g.add(m);
    };
    for (const r of [...z.copyZones, ...z.mirrorZones]) fill(r, "#000000", 0.28);
    for (const r of z.collisionZones) fill(r, "#e5484d", 0.35);
    for (const r of z.marginBands) fill(r, "#f5a524", 0.25);
    const p = z.primaryZone;
    const edge = new THREE.LineSegments(
      new THREE.EdgesGeometry(new THREE.PlaneGeometry(p[2] - p[0], p[3] - p[1])),
      new THREE.LineBasicMaterial({ color: css("--accent") }),
    );
    edge.position.set((p[0] + p[2]) / 2, (p[1] + p[3]) / 2, 0.05);
    g.add(edge);
  }

  export function setView(name: "iso" | "top" | "front" | "fit") {
    if (!camera || !orbit) return;
    const round = bed.shape === "circle";
    const off = originOf(activePlate);
    const [cx, cy] = (round || bed.centered ? [0, 0] : [bed.x / 2, bed.y / 2]).map((v, i) => v + (i ? off.y : off.x));
    const span = Math.max(bed.x, bed.y, bed.h);
    orbit.target.set(cx, cy, name === "top" ? 0 : bed.h * 0.15);
    if (name === "top") camera.position.set(cx, cy - 0.001, span * 2.2);
    else if (name === "front") camera.position.set(cx, cy - span * 2.1, bed.h * 0.4);
    else camera.position.set(cx - span * 0.35, cy - span * 1.9, span * 1.3);
    orbit.update();
  }

  /** Kamera na aktywną płytę: ten sam kierunek patrzenia, odległość jak w widoku izometrycznym. */
  export function fitPlate() {
    if (!camera || !orbit) return;
    const round = bed.shape === "circle";
    const off = originOf(activePlate);
    const [cx, cy] = round || bed.centered ? [0, 0] : [bed.x / 2, bed.y / 2];
    const span = Math.max(bed.x, bed.y, bed.h);
    const dir = camera.position.clone().sub(orbit.target);
    if (dir.lengthSq() < 1e-9) dir.set(-0.35, -1.9, 1.3);
    orbit.target.set(cx + off.x, cy + off.y, bed.h * 0.15);
    camera.position.copy(orbit.target).addScaledVector(dir.normalize(), span * 2.35);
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
      const off = originOf(o.plate);
      m.position.x += off.x;
      m.position.y += off.y;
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
      syncHeightOverlay(o, m);
    }
    attachGizmo();
    if (renderer) renderer.domElement.style.cursor = tool === "paint" && mode === "prepare" ? "crosshair" : "";
    if (ring && (tool !== "paint" || mode !== "prepare")) ring.visible = false;
  }

  // ---------- kolory wysokości warstw ----------
  const HEIGHT_VERT = `varying float vZ; varying vec3 vN;
    void main() { vec4 wp = modelMatrix * vec4(position, 1.0); vZ = wp.z; vN = normalize(normalMatrix * normal);
      gl_Position = projectionMatrix * viewMatrix * wp; }`;
  const HEIGHT_FRAG = `uniform sampler2D map; uniform float scale; varying float vZ; varying vec3 vN;
    void main() { vec3 c = texture2D(map, vec2(clamp(vZ * scale, 0.0, 1.0), 0.5)).rgb;
      float l = 0.5 + 0.5 * abs(dot(normalize(vN), normalize(vec3(0.3, 0.45, 0.85))));
      gl_FragColor = vec4(c * l, 1.0); }`;

  /** Pasy koloru wg wysokości warstwy na obiekcie (nakładka dzieląca geometrię z obiektem). */
  function syncHeightOverlay(o: PlateObject, m: THREE.Mesh) {
    const lc = layerColors && layerColors.id === o.id && mode === "prepare" ? layerColors : null;
    let ov = m.children.find((c) => c.userData.heightOverlay) as THREE.Mesh | undefined;
    if (!lc) {
      if (ov) {
        m.remove(ov);
        const mat = ov.material as THREE.ShaderMaterial;
        mat.uniforms.map.value.dispose();
        mat.dispose();
      }
      return;
    }
    const n = lc.h.length;
    const data = new Uint8Array(n * 4);
    for (let i = 0; i < n; i++) {
      const c = heightColor(lc.h[i], lc.min, lc.max);
      data.set([c[0] * 255, c[1] * 255, c[2] * 255, 255], i * 4);
    }
    const mat = ov?.material as THREE.ShaderMaterial | undefined;
    const old = mat?.uniforms.map.value as THREE.DataTexture | undefined;
    if (ov && mat && old && old.image.width === n) {
      (old.image.data as Uint8Array).set(data);
      old.needsUpdate = true;
      mat.uniforms.scale.value = 1 / (n * lc.step);
      return;
    }
    if (ov) {
      m.remove(ov);
      old?.dispose();
      mat?.dispose();
    }
    const tex = new THREE.DataTexture(data, n, 1, THREE.RGBAFormat);
    tex.magFilter = THREE.LinearFilter;
    tex.minFilter = THREE.LinearFilter;
    tex.needsUpdate = true;
    ov = new THREE.Mesh(
      m.geometry,
      new THREE.ShaderMaterial({
        uniforms: { map: { value: tex }, scale: { value: 1 / (n * lc.step) } },
        vertexShader: HEIGHT_VERT,
        fragmentShader: HEIGHT_FRAG,
        polygonOffset: true,
        polygonOffsetFactor: -1,
        polygonOffsetUnits: -1,
      }),
    );
    ov.raycast = () => {};
    ov.userData = { heightOverlay: true };
    m.add(ov);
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

  type PaintState = { seam: PaintChannel; support: PaintChannel; color?: PaintChannel };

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
    const key = paint ? `${(paint as ObjectPaint).rev ?? "stroke"}:${paintMode}:${modelColors.join(",")}` : "";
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
    // Kolory pod spodem (szew i podpory widać na nich); kolor stanu = kolor filamentu.
    if (paint.color) {
      const cache = new Map<number, THREE.Color>();
      const fil = (s: number) => {
        let c = cache.get(s);
        if (!c) {
          c = new THREE.Color(filamentColor(modelColors[s - 1] ?? "") ?? css("--accent"));
          cache.set(s, c);
        }
        return c;
      };
      layers.unshift([paint.color, fil]);
    }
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
  let stroke: ({ id: number; erase: boolean; changed: boolean; mode: typeof paintMode; color_state: number } & PaintState) | null = null;
  let ring: THREE.Mesh | undefined;
  let hoverFrame = 0;

  /** Kanały i stany, które ustawia pędzel w bieżącym trybie. */
  function brushTargets(s: PaintState & { erase: boolean; mode: typeof paintMode; color_state: number }): [PaintChannel, number][] {
    // Tryb z początku pociągnięcia: tylko jego kanały są skopiowane (reszta współdzielona).
    const paintMode = s.mode;
    if (paintMode === "color") return s.color ? [[s.color, s.erase ? PAINT_NONE : s.color_state]] : [];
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
      const off = originOf(o.plate);
      const x = o.x + (m.position.x - off.x - bp.x), y = o.y + (m.position.y - off.y - bp.y);
      if (origins.length < 2) onchange(id, { x, y });
      else {
        // Upuszczony nad stołem innej płyty: obiekt przechodzi na tę płytę.
        const d = dropOnPlate(x + off.x, y + off.y, o.plate ?? 0, origins.length, rect);
        onchange(id, d.plate === (o.plate ?? 0) ? { x: d.x, y: d.y } : d);
      }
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

  // ---------- podgląd ----------
  /** Kopie podglądu dla drugiej głowicy IDEX: geometria wspólna z podglądem (ten sam zakres
   *  warstw), przekształcenie kopii / lustra z układu stref. */
  function syncGhosts(source: THREE.Mesh | undefined) {
    if (!scene) return;
    const ghosts = source ? (imexZones?.ghosts ?? []) : [];
    const key = `${source?.geometry.id ?? ""}|${JSON.stringify(ghosts)}`;
    if (key !== ghostKey) {
      for (const m of ghostMeshes) {
        scene.remove(m);
        (m.material as THREE.Material).dispose();
      }
      ghostMeshes = [];
      ghostKey = key;
      for (const gh of ghosts) {
        const m = new THREE.Mesh(
          source!.geometry,
          new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide, transparent: true, opacity: 0.45, depthWrite: false }),
        );
        m.frustumCulled = false;
        m.scale.set(gh.sx, gh.sy, 1);
        m.userData.ghost = gh;
        scene.add(m);
        ghostMeshes.push(m);
      }
    }
    const off = originOf(activePlate);
    for (const m of ghostMeshes) {
      const gh = m.userData.ghost as { dx: number; dy: number };
      m.position.set(off.x + gh.dx, off.y + gh.dy, 0);
      m.visible = mode === "preview";
    }
  }

  function syncPreview() {
    if (!scene) return;
    if (previewMesh?.geometry !== preview?.mesh) {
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
      syncGhosts(undefined);
      if (nozzle) nozzle.visible = false;
      return;
    }
    const n = preview.layerStart.length;
    const lo = Math.max(0, Math.min(layerLo, n - 1));
    const hi = Math.max(lo, Math.min(layerHi, n - 1));
    const ends = preview.pathEnds[hi];
    const end = move >= 0 && move < ends.length ? (move === 0 ? preview.layerStart[hi] : ends[move - 1]) : preview.layerEnd[hi];
    previewMesh.geometry.setDrawRange(preview.layerStart[lo], Math.max(0, end - preview.layerStart[lo]));
    syncGhosts(previewMesh);
    travelLines.geometry.setDrawRange(preview.travelStart[lo], Math.max(0, preview.travelEnd[hi] - preview.travelStart[lo]));
    const off = originOf(activePlate);
    for (const o of [previewMesh, travelLines, seamDots, retractDots]) o?.position.set(off.x, off.y, 0);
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
    if (at) nozzle.position.set(at.x + off.x, at.y + off.y, at.z);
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
    const isColor = paintMode === "color";
    if (isColor && colorTool === "fill" && hit.faceIndex != null) {
      fillColor(o, hit.faceIndex, erase ? PAINT_NONE : paintColor);
      return;
    }
    const touchSeam = paintMode === "seam" || paintMode === "erase";
    const touchSupport = paintMode !== "seam" && !isColor;
    const keep = (c: PaintChannel | undefined, touch: boolean) => (touch || !c ? copyChannel(c, n) : c);
    stroke = {
      id: o.id,
      seam: keep(o.paint?.seam, touchSeam),
      support: keep(o.paint?.support, touchSupport),
      color: isColor ? copyChannel(o.paint?.color, n) : o.paint?.color,
      erase,
      changed: false,
      mode: paintMode,
      color_state: paintColor,
    };
    if (orbit) orbit.enabled = false;
    renderer?.domElement.setPointerCapture(ev.pointerId);
    applyBrush(hit);
  }

  const neighborCache = new WeakMap<Float32Array, Int32Array>();

  /** Wypełnienie kolorem powierzchni od trójkąta `face` do kąta `fillAngle` (jeden krok cofania). */
  function fillColor(o: PlateObject, face: number, state: number) {
    const n = o.positions.length / 9;
    let nb = neighborCache.get(o.positions);
    if (!nb) {
      nb = triangleNeighbors(o.positions);
      neighborCache.set(o.positions, nb);
    }
    const color = copyChannel(o.paint?.color, n);
    let changed = false;
    for (const i of smartFill(o.positions, nb, face, fillAngle)) {
      if (getNode(color, i) === state) continue;
      setNode(color, i, state);
      changed = true;
    }
    onselect(o.id, false);
    if (!changed) return;
    const p = newPaint(o.paint?.seam ?? copyChannel(undefined, n), o.paint?.support ?? copyChannel(undefined, n), color);
    const c = paintCount(p);
    const paint = c.seam + c.support + c.color ? p : undefined;
    if (onpaint) onpaint(o.id, paint);
    else onchange(o.id, { paint });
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
      const p = newPaint(s.seam, s.support, s.color);
      const c = paintCount(p);
      const paint = c.seam + c.support + c.color ? p : undefined;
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
    if (id === null && onplate && origins.length > 1 && camera && renderer) {
      // Puste miejsce na stole innej płyty: ta płyta staje się aktywna.
      const bedHit = raycaster.intersectObjects(bedMeshes, false)[0];
      if (bedHit && bedHit.object.userData.plate !== activePlate) onplate(bedHit.object.userData.plate as number);
    }
    onselect(id, ev.shiftKey || ev.ctrlKey);
  }

  // ---------- cykl życia ----------
  $effect(() => {
    // Przezroczyste tło: poświatę pod stołem rysuje CSS kontenera.
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    } catch (error) {
      console.error(error);
      onwebglerror();
      return;
    }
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
      if (renderer && scene && camera) renderer.render(scene, camera);
      updateHeads();
    };
    // Pierwsza klatka bez śledzenia: updateHeads czyta stan nagłówków płyt i gdyby efekt go
    // zależnie odczytał, każdy obrót kamery budowałby widok od nowa (reset kamery, znikające modele).
    untrack(loop);
    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      el.removeEventListener("pointerdown", onPointerDown);
      el.removeEventListener("pointermove", onPointerMove);
      el.removeEventListener("pointerup", onPointerUp);
      cancelAnimationFrame(hoverFrame);
      gizmo?.dispose();
      orbit?.dispose();
      for (const m of meshes.values()) dispose(m);
      if (ring) dispose(ring);
      meshes.clear();
      renderer?.dispose();
      renderer?.domElement.remove();
    };
  });

  // ---------- nagłówki płyt ----------
  /** Położenie nagłówka każdej płyty na ekranie (px w widoku); null = poza kamerą. */
  let heads = $state<({ x: number; y: number } | null)[]>([]);
  const headPoint = new THREE.Vector3();
  function updateHeads() {
    if (!plateHeader || !camera || !host) return;
    const w = host.clientWidth, h = host.clientHeight;
    const next = origins.map((o) => {
      headPoint.set(rect[0] + o.x, rect[3] + o.y, 0).project(camera!);
      if (headPoint.z < -1 || headPoint.z > 1) return null;
      return { x: ((headPoint.x + 1) / 2) * w, y: ((1 - headPoint.y) / 2) * h };
    });
    // Aktualizacja tylko po ruchu (stan Svelte zmieniany co klatkę przerysowałby nagłówki).
    const same =
      next.length === heads.length &&
      next.every((p, i) => {
        const q = heads[i];
        return p && q ? Math.abs(p.x - q.x) < 0.5 && Math.abs(p.y - q.y) < 0.5 : p === q;
      });
    if (!same) heads = next;
  }

  let lastBedKey = "";
  $effect(() => {
    const key = `${bed.shape},${bed.x},${bed.y},${bed.h},${bed.centered}`;
    void [origins, activePlate, imexZones];
    buildBed();
    if (lastBedKey && key !== lastBedKey) setView("iso");
    lastBedKey = key;
  });


  $effect(() => {
    void [objects, selected, mode, tool, bed, paintMode, layerColors, origins, modelColors];
    syncObjects();
  });

  $effect(() => {
    void [preview, layerLo, layerHi, move, showTravel, showSeams, showRetracts, mode, activePlate, origins, imexZones];
    syncPreview();
  });
</script>

<div class="view" bind:this={host}>
  {#if plateHeader && mode === "prepare"}
    {#each heads as p, i (i)}
      {#if p}
        <div class="plate-head" style:left="{p.x >= 0 ? Math.max(66, p.x) : p.x}px" style:top="{p.y}px">{@render plateHeader(i)}</div>
      {/if}
    {/each}
  {/if}
</div>

<style>
  .view {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }
  .plate-head {
    position: absolute;
    z-index: 1;
    transform: translate(0, calc(-100% - 6px));
    pointer-events: auto;
  }
  .view :global(canvas) {
    display: block;
    width: 100%;
    height: 100%;
    outline: none;
  }
</style>
