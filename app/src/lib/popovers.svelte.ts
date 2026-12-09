// The top bar's popovers: the mode, your audio, everyone here and the invite menu. One is open at a
// time. The button opens it (Enter and Space click a button), Tab walks it, Escape and a click or
// focus outside close it, and Escape puts the focus back on the button.

class Popovers {
  /** The open popover's id, if any. */
  open = $state<string | null>(null);
  #boxes = new Map<string, HTMLElement>();

  /** Registers the element that holds a popover's button and its panel. The button carries `data-pop`. */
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

  /** Closes the open one, and with `focus`, puts the focus on its button. */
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
