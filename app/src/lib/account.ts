// The Discord sign-in as Rust tells it, and the words Settings makes of it. Pure: no Svelte and no
// DOM, so the tests run under node.

/** `picture` is a `data:image/png` URL Rust made, never a Discord address: the page loads nothing
 * from Discord. `friends` is null when Discord withholds the friends list, and 0 while a list that
 * could not be read is still to come. `notice` is a sentence to show while set: the sign-in service
 * is unreachable, or the clock is wrong. */
export type DiscordAccount =
  | { kind: "signedOut" }
  | { kind: "signingIn" }
  | { kind: "signedIn"; name: string; handle: string; picture: string | null; friends: number | null; pass: boolean; notice: string | null };

/** Zero may be a list not read yet, so it claims no count. */
export function friendsLine(count: number): string {
  if (count === 0) return "No friends from Discord yet";
  return `${count} ${count === 1 ? "friend" : "friends"} on Discord`;
}

/** What stands in for a missing picture. A whole code point, so an emoji is not cut in half. */
export function initial(name: string): string {
  return ([...name.trim()][0] ?? "?").toUpperCase();
}
