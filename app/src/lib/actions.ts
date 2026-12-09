// The release CSP has no 'unsafe-inline'. It blocks style attributes and `style.cssText`, which
// Svelte's `style:` sets, but not `style.setProperty`.
export function vars(node: HTMLElement | SVGElement, v: Record<string, string>) {
  const apply = (next: Record<string, string>) => {
    for (const [k, val] of Object.entries(next)) node.style.setProperty(k, val);
  };
  apply(v);
  return { update: apply };
}
