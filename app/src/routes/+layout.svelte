<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  // Czcionki dołączone do aplikacji (działają bez internetu).
  import "@fontsource-variable/inter";
  import "@fontsource/space-grotesk/500.css";
  import "@fontsource/space-grotesk/700.css";
  import "@fontsource/jetbrains-mono/500.css";
  import "../app.css";
  let { children } = $props();
</script>

{@render children()}
