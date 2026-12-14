<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Podgląd kamery drukarki. Domyślnie tryb adaptacyjny: kolejne zdjęcia (snapshot) ładowane
     w tle i rysowane na kanwie dopiero w całości – bez szarpania i szarych/czarnych pasów
     z niedokończonych klatek MJPEG. Gdy kamera nie daje zdjęć – zwykły strumień MJPEG. -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import Icon from "./Icon.svelte";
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
      <span class="err-icon"><Icon name="camera" size={22} stroke={1.5} /></span>
      {t("Cannot display the camera image.")}
      <button class="small" onclick={retry}><Icon name="refresh" size={13} /> {t("Try again")}</button>
    </div>
  {/if}
  {#if mode !== "error"}
    <span class="live"><span class="rec"></span>{t("Live")}</span>
  {/if}
  <button
    class="zoom"
    title={big ? t("Shrink (Esc)") : t("Enlarge")}
    aria-label={big ? t("Shrink (Esc)") : t("Enlarge")}
    onclick={() => (big = !big)}
  >
    <Icon name={big ? "close" : "scale"} size={15} />
  </button>
</div>
<svelte:window onkeydown={(e) => big && e.key === "Escape" && (big = false)} />

<style>
  .view {
    position: relative;
    display: flex;
    justify-content: center;
    align-items: center;
    width: 100%;
    min-height: 120px;
    line-height: 0;
    border-radius: 16px;
    overflow: hidden;
    background: #0a0b0e;
  }
  canvas,
  img {
    display: block;
    max-width: 100%;
    max-height: 420px;
    width: auto;
    height: auto;
  }
  .big {
    position: fixed;
    inset: 0;
    z-index: 50;
    border-radius: 0;
    background: rgba(5, 6, 8, 0.9);
    backdrop-filter: blur(6px);
    padding: 24px;
    animation: fade 0.2s ease both;
  }
  .big canvas,
  .big img {
    max-height: calc(100vh - 48px);
    width: auto;
    height: 100%;
    object-fit: contain;
    border-radius: 16px;
    animation: pop 0.32s var(--ease-spring) both;
  }
  .frame {
    position: static;
    display: inline-block;
    max-width: 100%;
  }
  .big .frame {
    height: 100%;
    display: flex;
    justify-content: center;
  }
  .fps,
  .live,
  .zoom {
    position: absolute;
    background: rgba(22, 25, 32, 0.86);
    border: 1px solid rgba(255, 255, 255, 0.07);
    backdrop-filter: blur(10px);
    line-height: 1;
  }
  .fps {
    left: 10px;
    bottom: 10px;
    padding: 4px 8px;
    border-radius: 999px;
    color: #c8ced8;
    font-size: 11px;
    font-family: var(--mono);
  }
  .live {
    left: 10px;
    top: 10px;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 5px 10px 5px 8px;
    border-radius: 999px;
    color: #f3f4f6;
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.1em;
    text-transform: uppercase;
  }
  .rec {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #ef4444;
    animation: rec 1.8s ease-out infinite;
  }
  @keyframes rec {
    0% {
      box-shadow: 0 0 0 0 rgba(239, 68, 68, 0.6);
    }
    100% {
      box-shadow: 0 0 0 7px rgba(239, 68, 68, 0);
    }
  }
  .zoom {
    right: 10px;
    top: 10px;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border-radius: 9px;
    color: #e8eaed;
    cursor: pointer;
    opacity: 0;
    transform: scale(0.9);
    transition:
      opacity 0.18s ease,
      transform 0.2s var(--ease-out),
      background-color 0.16s ease;
  }
  .zoom:hover {
    background: rgba(40, 44, 54, 0.92);
  }
  .view:hover .zoom,
  .big .zoom,
  .zoom:focus-visible {
    opacity: 1;
    transform: none;
  }
  .big .zoom {
    right: 32px;
    top: 32px;
  }
  .big .live,
  .big .fps {
    left: 32px;
  }
  .big .live {
    top: 32px;
  }
  .big .fps {
    bottom: 32px;
  }
  .err {
    display: flex;
    flex-direction: column;
    gap: 10px;
    align-items: center;
    padding: 40px 16px;
    line-height: 1.4;
    color: var(--muted);
    font-size: 12.5px;
    text-align: center;
  }
  .err-icon {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 12px;
    background: var(--card);
    color: var(--muted);
  }
  .err .small {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
</style>
