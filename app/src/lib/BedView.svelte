<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Widok 3D stołu i przestrzeni roboczej drukarki (Z do góry, jednostki: mm). -->
<script lang="ts">
  import * as THREE from "three";
  import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";

  interface Props {
    shape: string;
    sizeX: number;
    sizeY: number;
    height: number;
  }
  let { shape, sizeX, sizeY, height }: Props = $props();

  let host: HTMLDivElement;
  let renderer: THREE.WebGLRenderer | undefined;
  let scene: THREE.Scene | undefined;
  let camera: THREE.PerspectiveCamera | undefined;
  let controls: OrbitControls | undefined;
  let bedGroup: THREE.Group | undefined;

  function css(name: string): string {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || "#888";
  }

  function buildBed() {
    if (!scene) return;
    if (bedGroup) {
      scene.remove(bedGroup);
      bedGroup.traverse((o) => {
        const m = o as THREE.Mesh;
        m.geometry?.dispose();
        (m.material as THREE.Material | undefined)?.dispose();
      });
    }
    const g = new THREE.Group();
    const round = shape === "circle";
    const plateGeom = round
      ? new THREE.CircleGeometry(sizeX / 2, 96)
      : new THREE.PlaneGeometry(sizeX, sizeY);
    const plate = new THREE.Mesh(
      plateGeom,
      new THREE.MeshStandardMaterial({ color: css("--bed"), roughness: 0.9 }),
    );
    if (!round) plate.position.set(sizeX / 2, sizeY / 2, 0);
    g.add(plate);

    // Siatka co 10 mm, mocniejsza co 50 mm.
    const minor: number[] = [];
    const major: number[] = [];
    const [x0, y0, x1, y1] = round
      ? [-sizeX / 2, -sizeX / 2, sizeX / 2, sizeX / 2]
      : [0, 0, sizeX, sizeY];
    for (let x = Math.ceil(x0 / 10) * 10; x <= x1; x += 10) {
      (x % 50 === 0 ? major : minor).push(x, y0, 0.05, x, y1, 0.05);
    }
    for (let y = Math.ceil(y0 / 10) * 10; y <= y1; y += 10) {
      (y % 50 === 0 ? major : minor).push(x0, y, 0.05, x1, y, 0.05);
    }
    for (const [pts, color] of [
      [minor, css("--grid-minor")],
      [major, css("--grid-major")],
    ] as const) {
      const geom = new THREE.BufferGeometry();
      geom.setAttribute("position", new THREE.Float32BufferAttribute(pts, 3));
      g.add(new THREE.LineSegments(geom, new THREE.LineBasicMaterial({ color })));
    }

    // Przestrzeń robocza (krawędzie prostopadłościanu / walca).
    const volGeom = round
      ? new THREE.EdgesGeometry(new THREE.CylinderGeometry(sizeX / 2, sizeX / 2, height, 64, 1, true), 30)
      : new THREE.EdgesGeometry(new THREE.BoxGeometry(sizeX, sizeY, height));
    const vol = new THREE.LineSegments(
      volGeom,
      new THREE.LineBasicMaterial({ color: css("--volume"), transparent: true, opacity: 0.5 }),
    );
    if (round) {
      vol.rotation.x = Math.PI / 2;
      vol.position.set(0, 0, height / 2);
    } else {
      vol.position.set(sizeX / 2, sizeY / 2, height / 2);
    }
    g.add(vol);

    // Osie przy początku układu.
    const axes = new THREE.AxesHelper(Math.min(sizeX, sizeY) * 0.15);
    axes.position.z = 0.1;
    g.add(axes);

    scene.add(g);
    bedGroup = g;

    const cx = round ? 0 : sizeX / 2;
    const cy = round ? 0 : sizeY / 2;
    const span = Math.max(sizeX, sizeY, height);
    controls?.target.set(cx, cy, height * 0.2);
    camera?.position.set(cx - span * 0.35, cy - span * 1.9, span * 1.3);
    controls?.update();
  }

  $effect(() => {
    renderer = new THREE.WebGLRenderer({ antialias: true });
    renderer.setPixelRatio(window.devicePixelRatio);
    host.appendChild(renderer.domElement);

    scene = new THREE.Scene();
    scene.background = new THREE.Color(css("--viewport"));
    scene.add(new THREE.HemisphereLight(0xffffff, 0x444444, 2.2));
    const sun = new THREE.DirectionalLight(0xffffff, 1.2);
    sun.position.set(1, -1, 2);
    scene.add(sun);

    camera = new THREE.PerspectiveCamera(40, 1, 1, 10000);
    camera.up.set(0, 0, 1);
    controls = new OrbitControls(camera, renderer.domElement);
    controls.enableDamping = true;

    const resize = () => {
      const { clientWidth: w, clientHeight: h } = host;
      if (!w || !h || !renderer || !camera) return;
      renderer.setSize(w, h);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
    };
    const ro = new ResizeObserver(resize);
    ro.observe(host);
    resize();

    let frame = 0;
    const loop = () => {
      frame = requestAnimationFrame(loop);
      controls?.update();
      if (renderer && scene && camera) renderer.render(scene, camera);
    };
    loop();

    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      controls?.dispose();
      renderer?.dispose();
      renderer?.domElement.remove();
    };
  });

  $effect(() => {
    // Odczyt zależności, żeby efekt reagował na zmianę wymiarów.
    void [shape, sizeX, sizeY, height];
    buildBed();
  });
</script>

<div class="view" bind:this={host}></div>

<style>
  .view {
    position: absolute;
    inset: 0;
  }
  .view :global(canvas) {
    display: block;
  }
</style>
