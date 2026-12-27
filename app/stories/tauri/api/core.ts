import { invoke as answer } from "../backend";

export const invoke = <T>(cmd: string, args?: Record<string, unknown>) => answer(cmd, args) as Promise<T>;
