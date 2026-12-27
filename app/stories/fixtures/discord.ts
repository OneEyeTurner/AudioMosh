// The Discord accounts the stories sign in as. Every name is made up, and the picture is a drawing
// in the shape Rust hands the page: a PNG as a data URL.
import type { DiscordAccount } from "../../src/lib/account";

const PICTURE =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAAAsElEQVR42u3YwQmAMAwF0Gzg1QGcz6O4j7s5hzcRSkPSNvVXP+QY+A/EtKlM2wpVQhBBBBFEEEG9QMe5K9UVpFMqWRKnKTNJqKbAJNEar0k6aFwm6aOxmwYEtdIYTW7QPC935VKVnsagZ1LOpPfUglxhxp7vgtKkNM/Sw0/2a1D9HGoPih7Wo4EGOMsIMptyQ1n5AWMvaG+C4O7UiFsH4l6GuLki7vaIrx98sCIIGnQBcISiS0JmGnUAAAAASUVORK5CYII=";

export function signedIn(change: Partial<Extract<DiscordAccount, { kind: "signedIn" }>> = {}): DiscordAccount {
  return { kind: "signedIn", name: "Ada", handle: "ada.static", picture: PICTURE, friends: 37, pass: true, notice: null, ...change };
}
