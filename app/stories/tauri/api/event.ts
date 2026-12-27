import { listen as subscribe } from "../backend";

export const listen = async <T>(event: string, handler: (e: { event: string; id: number; payload: T }) => void) =>
  subscribe(event, handler as Parameters<typeof subscribe>[1]);
