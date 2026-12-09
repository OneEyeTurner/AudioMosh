class Popovers {
  open = $state<string | null>(null);
  #boxes = new Map<string, HTMLElement>();

  box = (node: HTMLElement, id: string) => {
    this.#boxes.set(id, node);
    return {
      destroy: () => {
        if (this.#boxes.get(id) === node) this.#boxes.delete(id);
      },
    };
  };

  toggle(id: string) {
    this.open = this.open === id ? null : id;
  }

  show(id: string) {
    this.open = id;
  }

  close(focus = false) {
    const id = this.open;
    this.open = null;
    if (focus && id) this.#boxes.get(id)?.querySelector<HTMLElement>("[data-pop]")?.focus();
  }

  #inside(target: EventTarget | null) {
    return !!this.open && target instanceof Node && !!this.#boxes.get(this.open)?.contains(target);
  }

  onclick = (e: MouseEvent) => {
    if (this.open && !this.#inside(e.target)) this.open = null;
  };

  // A dialog on top of the page, such as the share sheet, answers Escape itself.
  onkeydown = (e: KeyboardEvent) => {
    if (this.open && e.key === "Escape" && !document.querySelector("dialog[open]")) this.close(true);
  };

  /** Focus that leaves the open popover for another control closes it. Focus that goes nowhere,
   * as in a click on its blank space, leaves it open. */
  onfocusout = (e: FocusEvent) => {
    if (this.open && e.relatedTarget instanceof Node && !this.#inside(e.relatedTarget) && !document.querySelector("dialog[open]")) this.open = null;
  };
}

export const pop = new Popovers();
