// Shared by the modal dialogs (Settings, Library, Favorites).

/** Keeps Tab inside a modal dialog. A modal dialog already makes the page behind it inert; this
 * also keeps Tab from leaving it for the webview's host window, and brings focus back if it fell
 * out. */
export function trapTab(dlg: HTMLDialogElement, e: KeyboardEvent) {
  if (e.key !== "Tab") return;
  const all = dlg.querySelectorAll<HTMLElement>("button:not([tabindex='-1']), [href], input, select, textarea, [tabindex]:not([tabindex='-1'])");
  const els = [...all].filter((el) => !el.matches(":disabled") && el.getClientRects().length > 0);
  if (!els.length) return;
  const first = els[0];
  const last = els[els.length - 1];
  const at = document.activeElement;
  const inside = at instanceof HTMLElement && dlg.contains(at) && at !== dlg;
  if (e.shiftKey && (!inside || at === first)) {
    e.preventDefault();
    last.focus();
  } else if (!e.shiftKey && (!inside || at === last)) {
    e.preventDefault();
    first.focus();
  }
}
