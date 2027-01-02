<script lang="ts">
  const PATHS = {
    apps: "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z",
    system: "M3 5h18v11H3z M8 20h8 M12 16v4",
    device: "M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z M5 11a7 7 0 0 0 14 0 M12 18v3",
    file: "M9 18V5l12-2v13 M6 15a3 3 0 1 0 0 6 3 3 0 0 0 0-6z M18 13a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    headphones: "M3 18v-6a9 9 0 0 1 18 0v6 M21 19a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3z M3 19a2 2 0 0 0 2 2h1a2 2 0 0 0 2-2v-3a2 2 0 0 0-2-2H3z",
    stage: "M6 4l14 8-14 8z",
    check: "M5 12l5 5L20 7",
    ballot: "M4 21h16 M5 21v-8h14v8 M9 8.5l2 2 4-4.5",
    list: "M9 6h11 M9 12h11 M9 18h11 M4.5 6h.01 M4.5 12h.01 M4.5 18h.01",
    heart: "M12 20.3l-1.3-1.2C5.6 14.5 2.5 11.6 2.5 8a4.9 4.9 0 0 1 5-5c1.7 0 3.4.8 4.5 2.1A6 6 0 0 1 16.5 3a4.9 4.9 0 0 1 5 5c0 3.6-3.1 6.5-8.2 11.1z",
    kick: "M15 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M8.5 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8z M17 8l5 5 M22 8l-5 5",
    copy: "M9 9h11v11H9z M5 15H4V4h11v1",
    leave: "M9 21H5V3h4 M16 17l5-5-5-5 M21 12H9",
    upload: "M12 16V4 M7 9l5-5 5 5 M4 20h16",
    download: "M12 4v12 M7 11l5 5 5-5 M4 20h16",
    refresh: "M20 11a8 8 0 1 0-2.3 5.7 M20 4v7h-7",
    stop: "M6 6h12v12H6z",
    close: "M6 6l12 12 M18 6L6 18",
    skip: "M5 5l10 7-10 7z M19 5v14",
    previous: "M19 5L9 12l10 7z M5 5v14",
    playPause: "M3 5l8 7-8 7z M15 5v14 M20 5v14",
    play: "M7 4l13 8-13 8z",
    pause: "M8 5v14 M16 5v14",
    trash: "M4 7h16 M9 7V4h6v3 M6 7l1 13h10l1-13",
    warning: "M12 3l10 18H2z M12 10v5 M12 18v.01",
    speaker: "M4 9v6h4l5 4V5L8 9z M16 9a4 4 0 0 1 0 6 M19 6a8 8 0 0 1 0 12",
    network: "M5 20v-4 M10 20v-8 M15 20V8 M20 20V4",
    plus: "M12 5v14 M5 12h14",
    minus: "M5 12h14",
    sliders: "M4 6h9 M17 6h3 M4 12h3 M11 12h9 M4 18h11 M19 18h1 M15 4v4 M9 10v4 M17 16v4",
    repeat: "M17 2l4 4-4 4 M3 11V9a3 3 0 0 1 3-3h15 M7 22l-4-4 4-4 M21 13v2a3 3 0 0 1-3 3H3",
    chevron: "M6 9l6 6 6-6",
    link: "M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7 M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7",
    crown: "M3 8l4 4 5-7 5 7 4-4-2 11H5z",
    external: "M14 4h6v6 M20 4l-9 9 M18 14v6H4V6h6",
    library: "M5 4v16 M9.5 4v16 M14 4v16 M17.5 5.5l3.5 14",
    search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14z M20 20l-4-4",
    favorites: "M3 6h13 M3 11.5h7 M3 17h5 M17 21l-.8-.7c-2.8-2.5-4.6-4.1-4.6-6.1A2.7 2.7 0 0 1 14.3 11.5c.9 0 1.9.5 2.7 1.3.8-.8 1.8-1.3 2.7-1.3a2.7 2.7 0 0 1 2.7 2.7c0 2-1.8 3.6-4.6 6.1z",
    queue: "M4 6h11 M4 12h11 M4 18h7 M17 15l4 3-4 3z",
    bookmark: "M6.5 3.5h11v17l-5.5-4.2-5.5 4.2z",
    gear: "M10 4.7L10.4 2.1L13.6 2.1L14 4.7L15.8 5.4L17.9 3.9L20.1 6.1L18.6 8.2L19.3 10L21.9 10.4L21.9 13.6L19.3 14L18.6 15.8L20.1 17.9L17.9 20.1L15.8 18.6L14 19.3L13.6 21.9L10.4 21.9L10 19.3L8.2 18.6L6.1 20.1L3.9 17.9L5.4 15.8L4.7 14L2.1 13.6L2.1 10.4L4.7 10L5.4 8.2L3.9 6.1L6.1 3.9L8.2 5.4z M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    user: "M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2 M12 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8z",
    users: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M9 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8z M22 21v-2a4 4 0 0 0-3-3.9 M16 3.1a4 4 0 0 1 0 7.8",
    palette: "M12 3a9 9 0 0 0 0 18c1.1 0 2-.9 2-2 0-.5-.2-1-.5-1.3-.3-.4-.5-.8-.5-1.3 0-1.1.9-2 2-2h2.4A4.6 4.6 0 0 0 21 9.8C21 6 17 3 12 3z M7.5 11.5h.01 M9.5 7.5h.01 M14.5 7.5h.01",
    chat: "M21 12a8 8 0 0 1-11.6 7.1L4 20l1.1-4.6A8 8 0 1 1 21 12z",
    grip: "M9 6h.01 M15 6h.01 M9 12h.01 M15 12h.01 M9 18h.01 M15 18h.01",
    lock: "M5 11h14v10H5z M8 11V7a4 4 0 0 1 8 0v4",
    info: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 11v5 M12 8h.01",
  } as const;

  let { name, size = 16, filled = false }: { name: keyof typeof PATHS; size?: number; filled?: boolean } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill={filled ? "currentColor" : "none"}
  stroke="currentColor"
  stroke-width="2"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  <path d={PATHS[name]} />
</svg>
