// Stand-ins for Discord profile pictures. The app's CSP lets no remote image in, so each is a small
// drawing in a data URI. None shows a real person.

const uri = (body: string) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">${body}</svg>`)}`;

type Hair = "bob" | "bun" | "crop";
const HAIR: Record<Hair, string> = {
  bob: `<path d="M16 34c-2-16 6-25 16-25s18 9 16 25l-5 1c1-9-2-15-11-15s-12 6-11 15z"/>`,
  bun: `<circle cx="32" cy="9" r="6"/><path d="M19 27c0-10 6-15 13-15s13 5 13 15c-4-5-9-7-13-7s-9 2-13 7z"/>`,
  crop: `<path d="M19 26c-1-10 5-15 13-15 9 0 14 6 13 15-2-4-5-6-8-6H27c-3 0-6 2-8 6z"/>`,
};

function portrait(ground: string, skin: string, hair: string, top: string, cut: Hair): string {
  return uri(
    `<rect width="64" height="64" fill="${ground}"/><path d="M8 64c0-13 10-20 24-20s24 7 24 20z" fill="${top}"/><rect x="27" y="36" width="10" height="11" rx="4" fill="${skin}"/><circle cx="32" cy="27" r="12" fill="${skin}"/><g fill="${hair}">${HAIR[cut]}</g>`,
  );
}

const cat = uri(
  `<rect width="64" height="64" fill="#fde68a"/><path d="M13 30l2-19 13 9zM51 30l-2-19-13 9z" fill="#44403c"/><ellipse cx="32" cy="37" rx="21" ry="18" fill="#57534e"/><circle cx="24" cy="34" r="3.5" fill="#fde68a"/><circle cx="40" cy="34" r="3.5" fill="#fde68a"/><path d="M29 42l3 3 3-3z" fill="#fda4af"/>`,
);
const sunset = uri(
  `<defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#312e81"/><stop offset="0.6" stop-color="#f472b6"/><stop offset="1" stop-color="#fdba74"/></linearGradient></defs><rect width="64" height="64" fill="url(#s)"/><circle cx="32" cy="40" r="11" fill="#fef3c7"/><path d="M0 44c10-6 20-6 32 0s22 6 32 0v20H0z" fill="#1e1b4b"/>`,
);
const plant = uri(
  `<rect width="64" height="64" fill="#ecfccb"/><path d="M32 44c-14-2-18-12-17-22 10 1 17 8 17 22zM32 44c14-2 18-12 17-22-10 1-17 8-17 22zM32 40c-5-10-4-20 0-28 4 8 5 18 0 28z" fill="#15803d"/><path d="M21 42h22l-3 16H24z" fill="#c2410c"/>`,
);
const rings = uri(
  `<rect width="64" height="64" fill="#0f172a"/><circle cx="24" cy="38" r="26" fill="#0ea5e9"/><circle cx="24" cy="38" r="18" fill="#0f172a"/><circle cx="24" cy="38" r="11" fill="#f97316"/><circle cx="24" cy="38" r="4" fill="#0f172a"/>`,
);
const peaks = uri(
  `<rect width="64" height="64" fill="#bae6fd"/><circle cx="47" cy="16" r="6" fill="#fff"/><path d="M0 56l20-30 12 16 10-12 22 26v8H0z" fill="#334155"/><path d="M20 26l6 8-6 2-5-2z" fill="#f8fafc"/>`,
);
const moon = uri(
  `<rect width="64" height="64" fill="#1e293b"/><circle cx="30" cy="30" r="17" fill="#e2e8f0"/><circle cx="38" cy="25" r="15" fill="#1e293b"/><circle cx="48" cy="46" r="2" fill="#e2e8f0"/><circle cx="14" cy="50" r="1.5" fill="#e2e8f0"/>`,
);
const waves = uri(
  `<rect width="64" height="64" fill="#ccfbf1"/><path d="M0 26c8-8 16-8 24 0s16 8 24 0 12-6 16-2v12H0z" fill="#2dd4bf"/><path d="M0 40c8-8 16-8 24 0s16 8 24 0 12-6 16-2v26H0z" fill="#0f766e"/>`,
);
const checks = uri(
  `<rect width="64" height="64" fill="#fafafa"/><path d="M0 0h16v16H0zM32 0h16v16H32zM16 16h16v16H16zM48 16h16v16H48zM0 32h16v16H0zM32 32h16v16H32zM16 48h16v16H16zM48 48h16v16H48z" fill="#7c3aed"/>`,
);
const bolt = uri(`<rect width="64" height="64" fill="#facc15"/><path d="M36 8L16 36h13l-3 20 22-30H34z" fill="#18181b"/>`);

/** A picture for each made-up friend, by name. */
export const PICTURES = {
  Ada: portrait("#c7d2fe", "#e8b796", "#3f2a1d", "#4338ca", "bob"),
  Bix: cat,
  Cleo: sunset,
  Dot: portrait("#fecdd3", "#8d5a3b", "#1c1917", "#be123c", "bun"),
  Echo: rings,
  Fern: portrait("#d9f99d", "#a9714b", "#14532d", "#3f6212", "bun"),
  Gus: bolt,
  Hale: moon,
  Ivo: portrait("#e2e8f0", "#f0c8a8", "#111827", "#334155", "crop"),
  Juno: plant,
  Kit: checks,
  Lark: portrait("#fed7aa", "#6f4630", "#facc15", "#9a3412", "bob"),
  Miro: portrait("#a7f3d0", "#f1c9a5", "#b45309", "#065f46", "crop"),
  Moss: waves,
  Nell: portrait("#ddd6fe", "#e3ad86", "#7f1d1d", "#5b21b6", "bun"),
  Pax: peaks,
  Wren: portrait("#fde68a", "#c98f62", "#f8fafc", "#7c2d12", "crop"),
};
export type Pictured = keyof typeof PICTURES;
