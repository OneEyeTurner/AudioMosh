import "./app.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { resolveMotion, resolveTheme } from "./lib/appearance";

// The saved settings arrive a moment after the first paint. Until then, follow the system.
const root = document.documentElement;
root.dataset.theme = resolveTheme("system", matchMedia("(prefers-color-scheme: light)").matches);
root.dataset.motion = resolveMotion("system", matchMedia("(prefers-reduced-motion: reduce)").matches);

export default mount(App, { target: document.getElementById("app")! });
