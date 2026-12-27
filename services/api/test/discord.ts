// Discord, as the tests see it. vitest.config.ts gives `outbound` to workerd as the network, so a
// test that calls the Worker's own entry point makes a real `fetch` and gets these answers.
import vectors from "./vectors/pass.json" with { type: "json" };

export const APP_ID = "1579251998383939636";

/** What Discord answers for a token of this app with the `identify` scope. */
export const ME = {
  application: { id: APP_ID, name: "AudioMosh" },
  scopes: ["identify", "relationships.read"],
  expires: "2027-01-03T00:00:00+00:00",
  user: { id: vectors.passes[0]!.discord_id, username: "bix" },
};

/** Discord answers this token with a redirect to `ELSEWHERE`. */
export const REDIRECTED_TOKEN = "redirect-me";
const ELSEWHERE = "https://elsewhere.invalid/me";

/** The whole network: Discord's `GET /oauth2/@me`, and the place its redirect points to. */
export function outbound(request: Request): Response {
  if (request.method !== "GET") return new Response(null, { status: 405 });
  if (request.url === "https://discord.com/api/v10/oauth2/@me") {
    const authorization = request.headers.get("authorization");
    if (!request.headers.get("user-agent")?.startsWith("AudioMosh-PassService ")) {
      return Response.json({ message: "no user agent" }, { status: 403 });
    }
    if (authorization === `Bearer ${REDIRECTED_TOKEN}`) {
      return new Response(null, { status: 302, headers: { location: ELSEWHERE } });
    }
    if (authorization?.startsWith("Bearer ")) return Response.json(ME);
    return Response.json({ message: "401: Unauthorized", code: 0 }, { status: 401 });
  }
  // A client that follows the redirect gets a full answer here, and so would sign a pass.
  if (request.url === ELSEWHERE) return Response.json(ME);
  return new Response(null, { status: 404 });
}
