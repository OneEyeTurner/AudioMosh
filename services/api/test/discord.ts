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

/** One entry of `GET /users/@me/relationships`. Type 1 is a friend. */
export const relationship = (id: string, type = 1) => ({ id, type, nickname: null, user: { id, username: "u" } });

/** The one friend `outbound` gives every token. */
export const FRIEND_ID = "175928847299117063";

/** Discord answers this token with a redirect to `ELSEWHERE`. */
export const REDIRECTED_TOKEN = "redirect-me";
const ELSEWHERE = "https://elsewhere.invalid/me";

/**
 * The whole network: Discord's `GET /oauth2/@me` and `GET /users/@me/relationships`, and the place
 * its redirect points to.
 */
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
  if (request.url === "https://discord.com/api/v10/users/@me/relationships") {
    if (!request.headers.get("authorization")?.startsWith("Bearer ")) return new Response(null, { status: 401 });
    return Response.json([relationship(FRIEND_ID)]);
  }
  // A client that follows the redirect gets a full answer here, and so would sign a pass.
  if (request.url === ELSEWHERE) return Response.json(ME);
  return new Response(null, { status: 404 });
}

/** A Discord account of `discord()`, and the one access token that is its own. */
export interface Account {
  id: string;
  token: string;
  /** The application the token was issued to, and the scopes it was issued with. */
  appId: string;
  scopes: string[];
  friends: ReturnType<typeof relationship>[];
}

/**
 * Discord with accounts in it, for a test that hands the handler its own `fetch`. `calls` records
 * each request it got. `meanwhile` answers the friends request in place of the account's list.
 */
export function discord() {
  const accounts: Account[] = [];
  const calls: { path: string; token: string; redirect: string | undefined; hasTimeout: boolean }[] = [];
  const meanwhile = new Map<string, () => Response | Promise<Response>>();

  function account(change: Partial<Account> = {}): Account {
    const n = accounts.length + 1;
    const made: Account = {
      id: String(100000000000000000n + BigInt(n)),
      token: `token-${n}`,
      appId: APP_ID,
      scopes: ["identify", "relationships.read"],
      friends: [],
      ...change,
    };
    accounts.push(made);
    return made;
  }

  function befriend(one: Account, ...others: Account[]) {
    for (const other of others) {
      one.friends.push(relationship(other.id));
      other.friends.push(relationship(one.id));
    }
  }

  const fetch: typeof globalThis.fetch = async (input, init) => {
    const path = String(input).replace("https://discord.com/api/v10", "");
    const token = new Headers(init?.headers).get("authorization")?.replace(/^Bearer /, "") ?? "";
    calls.push({ path, token, redirect: init?.redirect, hasTimeout: init?.signal instanceof AbortSignal });
    const asker = accounts.find((a) => a.token === token);
    if (!asker) return Response.json({ message: "401: Unauthorized", code: 0 }, { status: 401 });
    if (path === "/oauth2/@me") {
      return Response.json({ application: { id: asker.appId }, scopes: asker.scopes, user: { id: asker.id } });
    }
    if (path === "/users/@me/relationships") return meanwhile.get(token)?.() ?? Response.json(asker.friends);
    return new Response(null, { status: 404 });
  };

  return { account, befriend, calls, meanwhile, fetch };
}
