<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Podgląd kamery drukarki. Domyślnie tryb adaptacyjny: kolejne zdjęcia (snapshot) ładowane
     w tle i rysowane na kanwie dopiero w całości – bez szarpania i szarych/czarnych pasów
     z niedokończonych klatek MJPEG. Gdy kamera nie daje zdjęć – zwykły strumień MJPEG. -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import { t } from "./i18n.svelte";
  import type { Webcam } from "./api";

  interface Props {
    camera: Webcam;
    /** Maks. liczba klatek na sekundę w trybie adaptacyjnym. */
    maxFps?: number;
  }
  let { camera, maxFps = 15 }: Props = $props();

  let canvas = $state<HTMLCanvasElement>();
  let mode = $state<"adaptive" | "stream" | "error">("adaptive");
  let fps = $state(0);
  let big = $state(false);
  let retryKey = $state(0);

  const snapshot = $derived(
    camera.snapshot_url ??
      (camera.stream_url?.includes("action=stream") ? camera.stream_url.replace("action=stream", "action=snapshot") : null),
  );
  const transform = $derived(
    `rotate(${camera.rotation}deg) scale(${camera.flip_h ? -1 : 1}, ${camera.flip_v ? -1 : 1})`,
  );

  let stop: (() => void) | null = null;

  $effect(() => {
    const url = snapshot;
    void retryKey;
    stop?.();
    stop = null;
    if (!url) {
      mode = camera.stream_url ? "stream" : "error";
      return;
    }
    mode = "adaptive";
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let frames: number[] = [];
    let failures = 0;
    const sep = url.includes("?") ? "&" : "?";

    const next = () => {
      if (!alive) return;
      if (document.hidden) {
        timer = setTimeout(next, 500);
        return;
      }
      const started = performance.now();
      const img = new Image();
      img.onload = () => {
        if (!alive || !canvas) return;
        failures = 0;
        if (canvas.width !== img.naturalWidth || canvas.height !== img.naturalHeight) {
          canvas.width = img.naturalWidth;
          canvas.height = img.naturalHeight;
        }
        canvas.getContext("2d")?.drawImage(img, 0, 0);
        const now = performance.now();
        frames = [...frames.filter((f) => now - f < 2000), now];
        fps = frames.length / 2;
        const wait = Math.max(0, 1000 / maxFps - (now - started));
        timer = setTimeout(next, wait);
      };
      img.onerror = () => {
        if (!alive) return;
        failures++;
        // Kamera bez zdjęć – strumień MJPEG; chwilowy błąd – ponów.
        if (failures >= 3) mode = camera.stream_url ? "stream" : "error";
        else timer = setTimeout(next, 1000);
      };
      img.src = `${url}${sep}_t=${Date.now()}`;
    };
    next();
    stop = () => {
      alive = false;
      clearTimeout(timer);
    };
    return () => stop?.();
  });

  onDestroy(() => stop?.());

  function retry() {
    retryKey++;
  }
</script>

<div class="view" class:big role="presentation" ondblclick={() => (big = !big)}>
  {#if mode === "adaptive"}
    <span class="frame">
      <canvas bind:this={canvas} style:transform={transform} aria-label={t("Camera image")}></canvas>
      <span class="fps">{t("{fps} fps", { fps: fps.toFixed(0) })}</span>
    </span>
  {:else if mode === "stream"}
    {#key `${camera.stream_url}-${retryKey}`}
      <img src={camera.stream_url} alt={t("Printer camera")} style:transform={transform} onerror={() => (mode = "error")} />
    {/key}
  {:else}
    <div class="err">
      {t("Cannot display the camera image.")}
      <button class="small" onclick={retry}>{t("Try again")}</button>
    </div>
  {/if}
  <button class="zoom" title={big ? t("Shrink (Esc)") : t("Enlarge")} onclick={() => (big = !big)}>{big ? "✕" : "⛶"}</button>
</div>
<svelte:window onkeydown={(e) => big && e.key === "Escape" && (big = false)} />

<style>
  .view {
    position: relative;
    display: flex;
    justify-content: center;
    align-items: center;
    width: 100%;
    line-height: 0;
  }
  canvas,
  img {
    display: block;
    max-width: 100%;
    max-height: 420px;
    width: auto;
    height: auto;
    border-radius: 6px;
  }
  .big {
    position: fixed;
    inset: 0;
    z-index: 50;
    background: rgba(0, 0, 0, 0.88);
    padding: 24px;
  }
  .big canvas,
  .big img {
    max-height: calc(100vh - 48px);
    width: auto;
    height: 100%;
    object-fit: contain;
  }
  .frame {
    position: relative;
    display: inline-block;
    max-width: 100%;
  }
  .big .frame {
    height: 100%;
    display: flex;
    justify-content: center;
  }
  .fps {
    position: absolute;
    left: 8px;
    bottom: 8px;
    padding: 2px 6px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.55);
    color: #ddd;
    font-size: 11px;
    line-height: 1.4;
    font-family: var(--mono);
  }
  .zoom {
    position: absolute;
    right: 8px;
    top: 8px;
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.55);
    color: #eee;
    cursor: pointer;
    line-height: 1;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .view:hover .zoom,
  .big .zoom {
    opacity: 1;
  }
  .big .zoom {
    right: 32px;
    top: 32px;
  }
  .err {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: center;
    padding: 40px 0;
    line-height: 1.4;
    color: var(--muted);
    font-size: 12.5px;
  }
</style>
