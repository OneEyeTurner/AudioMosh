// The release CSP has no 'unsafe-inline'. It blocks style attributes and `style.cssText`, which
// Svelte's `style:` sets, but not `style.setProperty`.
export function vars(node: HTMLElement, v: Record<string, string>) {
  const apply = (next: Record<string, string>) => {
    for (const [k, val] of Object.entries(next)) node.style.setProperty(k, val);
  };
  apply(v);
  return { update: apply };
}

/** Moves focus to the element with id `fallback` when this node leaves the page while focused,
 * so a keyboard user whose button disappears (Skip after the last track) is not dropped to the
 * top of the page. */
export function refocus(node: HTMLElement, fallback: string) {
  let id = fallback;
  return {
    update(next: string) {
      id = next;
    },
    destroy() {
      if (document.activeElement === node) queueMicrotask(() => document.getElementById(id)?.focus());
    },
  };
}
