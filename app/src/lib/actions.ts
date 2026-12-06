// CSP forbids style="" attributes; custom properties set through CSSOM are allowed.
export function vars(node: HTMLElement, v: Record<string, string>) {
  const apply = (next: Record<string, string>) => {
    for (const [k, val] of Object.entries(next)) node.style.setProperty(k, val);
  };
  apply(v);
  return { update: apply };
}
