<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts" module>
  /** Ikony liniowe 24×24 (obrys w kolorze tekstu). */
  export const ICONS = {
    plus: "M12 5v14M5 12h14",
    open: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
    save: "M5 4h11l3 3v13H5ZM8 4v5h7V4M8 20v-6h8v6",
    calib: "M4 20h16M7 20V10M12 20V4M17 20v-7",
    help: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.7.3-1 .8-1 1.5M12 17h.01",
    slice: "M4 7h16M4 12h16M4 17h10",
    send: "M5 12h12M13 6l6 6-6 6",
    export: "M12 4v11M7 10l5 5 5-5M5 20h14",
    trash: "M5 7h14M10 7V5h4v2M7 7l1 13h8l1-13",
    copy: "M9 9h11v11H9ZM5 15V4h11",
    arrange: "M4 4h7v7H4ZM13 4h7v7h-7ZM4 13h7v7H4ZM13 13h7v7h-7Z",
    move: "M12 3v18M3 12h18M12 3 9 6M12 3l3 3M12 21l-3-3M12 21l3-3M3 12l3-3M3 12l3 3M21 12l-3-3M21 12l-3 3",
    rotate: "M20 12a8 8 0 1 1-2.3-5.7M20 4v4h-4",
    scale: "M4 20 20 4M14 4h6v6M4 14v6h6",
    face: "M4 20h16M7 16l5-10 5 10Z",
    brush: "M20 4 11 13M14.5 9.5l-3.5-3.5M11 13l-1.5-1.5a3 3 0 0 0-4.2 0C3.8 13 5 15.5 3 18c3.5 1 7 .5 8.5-1a3 3 0 0 0 0-4.2Z",
    iso: "M12 3 20 7.5v9L12 21l-8-4.5v-9ZM4 7.5l8 4.5 8-4.5M12 12v9",
    top: "M4 4h16v16H4ZM4 9h16",
    front: "M4 6h16v14H4ZM8 6V3h8v3",
    edit: "M4 20h4L19 9l-4-4L4 16ZM13 7l4 4",
    import: "M12 3v12M7 10l5 5 5-5M4 21h16",
    chevron: "m8 10 4 4 4-4",
    close: "M6 6l12 12M18 6 6 18",
    check: "m5 12 5 5 9-10",
    cube: "M12 3 20 7.5v9L12 21l-8-4.5v-9ZM4 7.5l8 4.5 8-4.5M12 12v9",
    printer: "M3.5 3.5h17v17h-17ZM3.5 8h17M10 8v4h4V8M6 17h12",
    minus: "M5 12h14",
    winMin: "M6 12h12",
    winMax: "M6.5 6.5h11v11h-11Z",
    winRestore: "M6.5 9.5h8v8h-8ZM9.5 9.5v-3h8v8h-3",
    winClose: "M7 7l10 10M17 7 7 17",
    pause: "M8 5v14M16 5v14",
    play: "M7 5v14l12-7Z",
    stop: "M6 6h12v12H6Z",
    home: "M4 11 12 4l8 7M6 10v10h12V10",
    fan: "M12 12c0-4 1-8 4-8s3 4-4 8ZM12 12c4 0 8 1 8 4s-4 3-8-4ZM12 12c0 4-1 8-4 8s-3-4 4-8ZM12 12c-4 0-8-1-8-4s4-3 8 4Z",
    temp: "M10 14V5a2 2 0 1 1 4 0v9a4 4 0 1 1-4 0Z",
    camera: "M4 8h3l2-3h6l2 3h3v11H4ZM12 16a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
    refresh: "M20 11a8 8 0 0 0-14.7-4M4 4v4h4M4 13a8 8 0 0 0 14.7 4M20 20v-4h-4",
    settings: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM19 12l2-1-1-3-2 .3-1.4-1.4L17 5l-3-1-1 2h-2l-1-2-3 1 .3 2L5.9 7.3 4 7l-1 3 2 1v2l-2 1 1 3 2-.3 1.4 1.4L7 19l3 1 1-2h2l1 2 3-1-.3-2 1.4-1.4 2 .4 1-3-2-1Z",
    search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14ZM20 20l-4-4",
    layers: "M12 3 21 8l-9 5-9-5ZM3 13l9 5 9-5M3 17.5l9 5 9-5",
    eye: "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
    eyeOff: "M3 3l18 18M10.6 5.1A10 10 0 0 1 12 5c6.5 0 10 7 10 7a17 17 0 0 1-3 3.9M6.6 6.6C3.8 8.4 2 12 2 12s3.5 7 10 7a9.6 9.6 0 0 0 4.4-1.1M9.9 9.9a3 3 0 0 0 4.2 4.2",
    file: "M6 3h8l4 4v14H6ZM14 3v4h4",
    folder: "M3 6h6l2 2h10v11H3Z",
    history: "M3 12a9 9 0 1 0 3-6.7M3 4v4h4M12 7v5l3 2",
    queue: "M4 6h16M4 12h16M4 18h10",
    terminal: "M4 5h16v14H4ZM7 9l3 3-3 3M13 15h4",
    zap: "M13 3 4 14h7l-1 7 9-11h-7Z",
    warning: "M12 4 2 20h20ZM12 10v4M12 17h.01",
    info: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM12 11v5M12 8h.01",
    link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
    wifi: "M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0M12 19.5h.01",
    usb: "M12 3v14M9 6l3-3 3 3M8 10v3l4 2 4-2v-4M12 17a2 2 0 1 0 0 4 2 2 0 0 0 0-4Z",
    spool: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
    up: "m6 15 6-6 6 6",
    down: "m6 9 6 6 6-6",
    left: "m15 6-6 6 6 6",
    right: "m9 6 6 6-6 6",
    external: "M14 4h6v6M20 4l-9 9M18 14v6H4V6h6",
    star: "m12 3 2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.5 2.9 1-6.1L3.2 9.5l6.1-.9Z",
    upload: "M12 20V9M7 13l5-5 5 5M5 4h14",
    globe: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM3 12h18M12 3c2.5 2.5 3.5 5.5 3.5 9s-1 6.5-3.5 9c-2.5-2.5-3.5-5.5-3.5-9s1-6.5 3.5-9Z",
    wand: "M4 20 15 9M13 7l2-2 4 4-2 2ZM6 4v3M4.5 5.5h3M19 15v3M17.5 16.5h3",
    presets: "M4 6h16M4 12h16M4 18h10M18 16l2 2-2 2",
    undo: "M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 0 11H11",
    redo: "M15 14l5-5-5-5M20 9H9.5a5.5 5.5 0 0 0 0 11H13",
    lock: "M6 11h12v9H6ZM8.5 11V8a3.5 3.5 0 0 1 7 0v3",
    unlock: "M6 11h12v9H6ZM8.5 11V8a3.5 3.5 0 0 1 6.8-1.2",
  } as const;
  export type IconName = keyof typeof ICONS;
</script>

<script lang="ts">
  let { name, size = 18, stroke = 1.8 }: { name: IconName; size?: number; stroke?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"><path d={ICONS[name]} /></svg>
