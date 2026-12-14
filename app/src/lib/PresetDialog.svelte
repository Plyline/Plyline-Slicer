<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Okno edycji presetu drukarki albo filamentu (jak „Edytuj” w OrcaSlicer). Wspólna rama okien dialogowych. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";

  interface Props {
    title: string;
    onclose: () => void;
    children: Snippet;
    footer: Snippet;
    /** „small” – okno dopasowane do treści (formularze). */
    size?: "large" | "small";
  }
  let { title, onclose, children, footer, size = "large" }: Props = $props();
</script>

<svelte:window onkeydown={(e) => { if (e.key === "Escape") onclose(); }} />

<div class="backdrop" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) onclose(); }}>
  <div class="dialog" class:small={size === "small"} role="dialog" aria-modal="true" aria-label={title}>
    <header>
      <h2>{title}</h2>
      <button class="close" onclick={onclose} aria-label={t("Close")} title={t("Close")}><Icon name="close" size={16} /></button>
    </header>
    <div class="body">{@render children()}</div>
    <footer>{@render footer()}</footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(6, 7, 10, 0.62);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 50;
  }
  .dialog {
    width: min(760px, 92vw);
    height: min(820px, 90vh);
    display: grid;
    grid-template-rows: auto 1fr auto;
    grid-template-columns: minmax(0, 1fr);
    background: var(--panel);
    border: 1px solid #262b34;
    border-radius: 16px;
    box-shadow:
      0 30px 80px -20px rgba(0, 0, 0, 0.7),
      0 0 0 1px rgba(255, 255, 255, 0.02) inset;
    overflow: hidden;
  }
  .dialog.small {
    width: min(540px, 92vw);
    height: auto;
    max-height: 90vh;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 14px 12px 20px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    min-width: 0;
    font-family: var(--display);
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.01em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .close {
    flex: none;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    background: none;
    border: none;
    border-radius: 8px;
    color: var(--muted);
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .close:hover {
    background: #22262f;
    color: var(--text);
  }
  .body {
    min-height: 0;
    display: grid;
    grid-template-rows: auto auto 1fr;
    grid-template-columns: minmax(0, 1fr);
  }
  /* Okno dopasowane do treści: dłuższa treść przewija się w pionie zamiast wychodzić poza okno. */
  .dialog.small .body {
    overflow-y: auto;
  }
  .body :global(.groups) {
    min-height: 0;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 16px 12px 20px;
    border-top: 1px solid var(--line);
    background: rgba(255, 255, 255, 0.012);
  }
  footer > :global(form) {
    flex: 1;
  }

  /* Wspólne elementy treści okien (używane przez okna oparte na tej ramie). */
  .dialog :global(.callout) {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 9px 12px;
    border-radius: 10px;
    border: 1px solid;
    font-size: 12.5px;
    line-height: 1.45;
    word-break: break-word;
    animation: rise 0.3s var(--ease-out) both;
  }
  .dialog :global(.callout > svg) {
    flex: none;
    margin-top: 1px;
  }
  .dialog :global(.callout.warn) {
    background: rgba(227, 195, 90, 0.08);
    border-color: rgba(227, 195, 90, 0.28);
    color: var(--warn);
  }
  .dialog :global(.callout.err) {
    background: rgba(239, 107, 107, 0.08);
    border-color: rgba(239, 107, 107, 0.3);
    color: #f59a9a;
  }
  .dialog :global(.callout.ok) {
    background: rgba(74, 222, 128, 0.07);
    border-color: rgba(74, 222, 128, 0.26);
    color: #9ae6b4;
  }
  .dialog :global(.callout.info) {
    background: var(--card);
    border-color: var(--card-line);
    color: var(--muted);
  }
  .dialog :global(.section-label) {
    margin: 4px 0 0;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .dialog :global(.progress-bar) {
    position: relative;
    height: 8px;
    border-radius: 99px;
    background: var(--chip);
    overflow: hidden;
  }
  .dialog :global(.progress-bar > i) {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent) linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.4), transparent) 0 0 / 240px 100%
      repeat-y;
    box-shadow: 0 0 12px -2px rgba(245, 165, 36, 0.55);
    animation: shimmer 1.3s linear infinite;
    transition: width 0.2s var(--ease-out);
  }
</style>
