<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Widok 3D: stół, obiekty z uchwytami (przesuń / obróć / skaluj / połóż na ścianie)
     i podgląd ścieżek po cięciu. Z do góry, jednostki: mm. -->
<script lang="ts">
  import * as THREE from "three";
  import { untrack } from "svelte";
  import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
  import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
  import type { Bed, PlateObject } from "./scene";
  import { fitsBed, placement } from "./scene";
  import type { PreviewGeometry } from "./preview";
  import { nozzleAt } from "./preview";

  export type Tool = "select" | "move" | "rotate" | "scale" | "layflat";
  export type ObjectChange = Partial<Pick<PlateObject, "x" | "y" | "rot" | "scale" | "changes" | "ranges">>;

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
    onselect: (id: number | null, additive: boolean) => void;
    onchange: (id: number, change: ObjectChange) => void;
    /** Kolor filamentu (`#RRGGBB`, także z kanałem alfa); pusty = kolor motywu. */
    /** Kolor każdego filamentu (indeks = numer filamentu − 1). */
    modelColors?: string[];
  }
  let { bed, objects, selected, mode, tool, preview, layerLo, layerHi, move, showTravel, onselect, onchange, modelColors = [] }: Props =
    $props();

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
      new THREE.MeshStandardMaterial({ color: css("--bed"), roughness: 0.9 }),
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
    }
    attachGizmo();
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

  // ---------- podgląd ----------
  function syncPreview() {
    if (!scene) return;
    if (previewMesh?.geometry !== preview?.mesh) {
      for (const o of [previewMesh, travelLines]) {
        if (o) {
          scene.remove(o);
          (o.material as THREE.Material).dispose();
        }
      }
      previewMesh = travelLines = undefined;
      if (preview) {
        previewMesh = new THREE.Mesh(preview.mesh, new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide }));
        previewMesh.frustumCulled = false;
        travelLines = new THREE.LineSegments(preview.travel, new THREE.LineBasicMaterial({ color: "#59c2ff", transparent: true, opacity: 0.6 }));
        travelLines.frustumCulled = false;
        scene.add(previewMesh, travelLines);
      }
    }
    if (!preview || !previewMesh || !travelLines) {
      if (nozzle) nozzle.visible = false;
      return;
    }
    const n = preview.layerStart.length;
    const lo = Math.max(0, Math.min(layerLo, n - 1));
    const hi = Math.max(lo, Math.min(layerHi, n - 1));
    const ends = preview.pathEnds[hi];
    const end = move >= 0 && move < ends.length ? (move === 0 ? preview.layerStart[hi] : ends[move - 1]) : preview.layerEnd[hi];
    previewMesh.geometry.setDrawRange(preview.layerStart[lo], Math.max(0, end - preview.layerStart[lo]));
    travelLines.geometry.setDrawRange(preview.travelStart[lo], Math.max(0, preview.travelEnd[hi] - preview.travelStart[lo]));
    previewMesh.visible = mode === "preview";
    travelLines.visible = mode === "preview" && showTravel;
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
  }

  function onPointerUp(ev: PointerEvent) {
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
    el.addEventListener("pointerup", onPointerUp);

    const resize = () => {
      const { clientWidth: w, clientHeight: h } = host;
      if (!w || !h || !renderer || !camera) return;
      // Bez ustawiania stylu: płótno ma 100% rozmiaru kontenera z CSS.
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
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
    };
    loop();
    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      el.removeEventListener("pointerdown", onPointerDown);
      el.removeEventListener("pointerup", onPointerUp);
      gizmo?.dispose();
      orbit?.dispose();
      for (const m of meshes.values()) dispose(m);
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
    void [objects, selected, mode, tool, bed];
    syncObjects();
  });

  $effect(() => {
    void [preview, layerLo, layerHi, move, showTravel, mode];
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
