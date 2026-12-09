// Whether this window asks for less motion. `App` sets `data-motion` on the root from Settings and
// the system; this follows it for the parts that animate from script, such as the lasers.
const root = document.documentElement;
let reduce = $state(root.dataset.motion === "reduce");
new MutationObserver(() => (reduce = root.dataset.motion === "reduce")).observe(root, { attributes: true, attributeFilter: ["data-motion"] });

export const motion = {
  get reduce() {
    return reduce;
  },
};
