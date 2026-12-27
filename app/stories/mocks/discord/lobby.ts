import type { Component } from "svelte";
import { friends, nobodyInARoom, type FriendsView } from "./friends";
import { placed, spot } from "./placed";

/** The four states every friends list has, each as the real lobby with `List` beside the form. */
export function listStories<P extends { view: FriendsView }>(List: Component<P>, props: (view: FriendsView) => P) {
  const story = (view: FriendsView) => placed([spot(List, props(view), { into: ".lobby .mid", at: "end" })]);
  return {
    WithoutLiveStatus: story(friends(false)),
    WithLiveStatus: story(friends(true)),
    NobodyInARoom: story(nobodyInARoom(false)),
    SignedOut: story({ kind: "signedOut" }),
  };
}
