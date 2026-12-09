// The keys of a radio group built from rows with `role="radio"`: the arrows move and select,
// Home and End jump, Space and Enter pick the row that has focus. This module has no Svelte or
// Tauri imports, so `node --test` runs `radio.test.ts`.

/** Where a key sends the selection in a group of `count` rows now at `at`: the new index, or null
 * for a key the group ignores. The arrows wrap. */
export function radioTarget(key: string, at: number, count: number): number | null {
  if (count <= 0) return null;
  switch (key) {
    case "ArrowDown":
    case "ArrowRight":
      return (at + 1) % count;
    case "ArrowUp":
    case "ArrowLeft":
      return (at - 1 + count) % count;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return null;
  }
}

/** Whether `key` picks the row that has focus. */
export const radioPicks = (key: string): boolean => key === " " || key === "Enter";

/** Handles a keydown in a radio group: moves focus to the row `radioTarget` names and calls
 * `pick` with its index. Space and Enter pick the focused row. Returns true when the key was
 * the group's, so the caller can stop it. */
export function radioKeys(e: KeyboardEvent, group: HTMLElement, pick: (index: number) => void): boolean {
  const rows = [...group.querySelectorAll<HTMLElement>('[role="radio"]')];
  const at = rows.findIndex((r) => r === document.activeElement || r.contains(document.activeElement));
  if (at < 0) return false;
  if (radioPicks(e.key)) {
    e.preventDefault();
    pick(at);
    return true;
  }
  const to = radioTarget(e.key, at, rows.length);
  if (to === null) return false;
  e.preventDefault();
  rows[to].focus();
  pick(to);
  return true;
}
