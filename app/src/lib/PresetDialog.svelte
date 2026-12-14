<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Okno edycji presetu drukarki albo filamentu (jak „Edytuj” w OrcaSlicer). -->
<script lang="ts">
  import type { Snippet } from "svelte";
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
      <button class="close" onclick={onclose} aria-label={t("Close")}>✕</button>
    </header>
    <div class="body">{@render children()}</div>
    <footer>{@render footer()}</footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.55);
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
    border: 1px solid var(--line);
    border-radius: 10px;
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.5);
    overflow: hidden;
  }
  .dialog.small {
    width: min(520px, 92vw);
    height: auto;
    max-height: 90vh;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 14px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 15px;
  }
  .close {
    background: none;
    border: none;
    color: var(--muted);
    font-size: 16px;
    cursor: pointer;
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
    gap: 8px;
    padding: 10px 14px;
    border-top: 1px solid var(--line);
  }
  footer > :global(form) {
    flex: 1;
  }
</style>
