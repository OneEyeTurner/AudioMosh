// This module has no Svelte or Tauri imports, so `node --test` runs `passing.test.ts`.

/** How long "Added … to the queue." stays under the link box. */
export const ADDED_MS = 6000;

/** A line that shows for `ms`: `show` sets it and starts its time again, `clear` drops it at once. */
export class PassingLine {
  #set: (text: string) => void;
  #ms: number;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(set: (text: string) => void, ms: number) {
    this.#set = set;
    this.#ms = ms;
  }

  show(text: string): void {
    clearTimeout(this.#timer);
    this.#set(text);
    this.#timer = setTimeout(() => this.#set(""), this.#ms);
  }

  clear(): void {
    clearTimeout(this.#timer);
    this.#set("");
  }
}
