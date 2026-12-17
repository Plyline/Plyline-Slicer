<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Znak Plyline: litera P z warstw (górna, bursztynowa – warstwa w trakcie druku). Ta sama
     grafika co ikona programu (src-tauri/icons/icon.svg), bez ciemnego kafelka.
     `animated`: warstwy pojawiają się od dołu (kreator). -->
<script lang="ts">
  let { size = 24, animated = false }: { size?: number; animated?: boolean } = $props();

  const TEAL = "#22C4D8";
  const AMBER = "#F5B731";
  /** [x, y, szerokość, kolor] – kolejność od górnej warstwy. */
  const BARS: [number, number, number, string][] = [
    [64, 43, 112, AMBER],
    [64, 73, 40, TEAL],
    [148, 73, 44, TEAL],
    [64, 103, 40, TEAL],
    [148, 103, 44, TEAL],
    [64, 133, 112, TEAL],
    [64, 163, 40, TEAL],
    [64, 193, 40, TEAL],
  ];
  /** Wiersz warstwy licząc od dołu (0 = najniższa) – opóźnienie animacji. */
  const row = (y: number) => (193 - y) / 30;
</script>

<svg width={size} height={size} viewBox="56 36 144 184" class:animated aria-hidden="true">
  {#each BARS as [x, y, w, fill], i (i)}
    <rect {x} {y} width={w} height="20" rx="10" {fill} style:--d={`${row(y) * 70}ms`} />
  {/each}
</svg>

<style>
  .animated rect {
    animation: rise 0.5s var(--ease-out) both;
    animation-delay: var(--d);
  }
</style>
