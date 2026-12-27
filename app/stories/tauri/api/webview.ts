import { listen } from "../backend";

/** A story can `emit("tauri://drag-drop", { type: "enter", paths })` to show the drop target. */
export const getCurrentWebview = () => ({
  setZoom: async (_factor: number) => {},
  onDragDropEvent: async (handler: (e: { payload: unknown }) => void) => listen("tauri://drag-drop", handler),
});
