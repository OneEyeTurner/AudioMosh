// The prototype's entry: the app's own stylesheet, the stand-in backend, then the page.
import "../../../../../app/src/app.css";
import { mount } from "svelte";
import { install } from "./mock";
import Proto from "./Proto.svelte";

(globalThis as { mockCalls?: string[] }).mockCalls = [];
install();
mount(Proto, { target: document.getElementById("app")! });
