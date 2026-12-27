// The one Node function `main.ts` calls. `@types/node` would put Node's globals into the app's check.
declare module "node:url" {
  export function fileURLToPath(url: URL): string;
}
