<script lang="ts">
  // A mock of the Discord category of Settings with sign-in. It stands in for today's two boxes: one
  // box is left, and the Join button it shows replaces Ask to join. The boxes tick and nothing else happens.
  import Wordmark from "../../../src/lib/Wordmark.svelte";
  import DiscordFace from "./DiscordFace.svelte";
  import type { Account } from "./friends";

  let { account }: { account: Account } = $props();
</script>

<div class="mock-root">
  <div class="group" role="group" aria-labelledby="mock-discord-account">
    <h4 id="mock-discord-account" class="card-title">Account</h4>
    {#if account.kind === "signedOut"}
      <div class="setting">
        <div><button type="button" class="btn discord">Sign in with Discord</button></div>
        <p class="help">Signing in shares your Discord username and avatar with AudioMosh, and lets it see your friends list. Hosts recognize you on any device.</p>
        <p class="help">Your browser opens Discord, which asks you first. AudioMosh never sees your password.</p>
      </div>
    {:else}
      <div class="who">
        <DiscordFace name={account.name} size={40} />
        <span class="names">
          <b>{account.name}</b>
          <span class="help">{account.handle}</span>
        </span>
        <button type="button" class="btn btn-sm">Sign out</button>
      </div>
      {#if account.friends}
        <p class="count">{account.friends.total} friends on Discord · {account.friends.onAudioMosh} use AudioMosh</p>
      {:else}
        <div class="setting">
          <p class="count">Discord shared your profile and no friends list.</p>
          <p class="help">Your friends here are the people you have admitted in AudioMosh. Hosts still recognize you on any device.</p>
          <div><button type="button" class="btn btn-sm">Ask Discord again</button></div>
        </div>
      {/if}
    {/if}
  </div>

  {#if account.kind === "signedIn"}
    {@const list = account.friends}
    <div class="group" role="group" aria-labelledby="mock-discord-friends">
      <h4 id="mock-discord-friends" class="card-title">Friends</h4>
      <label class="check">
        <input type="checkbox" checked />
        <span>
          <span class="setting-label">Friends can walk in</span>
          {#if list}
            <span class="help">A Discord friend joins your room without asking while it has space. Everyone else still knocks.</span>
          {:else}
            <span class="help">Someone you have admitted before joins your room without asking while it has space. Everyone else still knocks.</span>
          {/if}
        </span>
      </label>
      <label class="check" class:off={!list}>
        <input type="checkbox" checked={list?.live} disabled={!list} />
        <span>
          <span class="setting-label">Show friends' live status</span>
          {#if !list}
            <span class="help">Needs your Discord friends list.</span>
          {:else if list.live}
            <span class="help">Friends who have AudioMosh open show their Discord status and what they are doing. Discord gave AudioMosh more access for this, including invites and managing your friends list. AudioMosh never changes your friends list.</span>
            <span class="help">Turning this off stops AudioMosh reading status at once. Friends stay listed either way.</span>
          {:else}
            <span class="help">See the Discord status of friends who have AudioMosh open, and what they are doing. Friends are listed without this.</span>
            <span class="help">When you tick this, Discord asks you for more access, including invites and managing your friends list. Discord offers it only as one bundle. AudioMosh never changes your friends list.</span>
          {/if}
        </span>
      </label>
    </div>
  {/if}

  <div class="group" role="group" aria-labelledby="mock-discord-profile">
    <h4 id="mock-discord-profile" class="card-title">Your Discord profile</h4>
    <div class="profile">
      <label class="check">
        <input type="checkbox" checked />
        <span>
          <span class="setting-label">Show my room on my Discord profile</span>
          <span class="help">While you are in a room your profile says Listening to AudioMosh, with a Join button. Friends see how many people are in the room, never names or songs.</span>
          {#if account.kind === "signedIn"}
            <span class="help">A friend who presses Join walks in, unless you turn off Friends can walk in. Everyone else knocks, and you choose Admit or Deny.</span>
          {:else}
            <span class="help">Everyone who presses Join knocks, and you choose Admit or Deny.</span>
          {/if}
          <span class="help">The Join button gives this computer's AudioMosh ID to whoever presses it, which can reveal its network address.</span>
        </span>
      </label>
      <div class="seen">
        <span class="help">What friends see</span>
        <div class="activity">
          <span class="app"><Wordmark /></span>
          <span class="names">
            <span class="kicker">Listening to AudioMosh</span>
            <b>In a room</b>
            <span class="help">5 of 16</span>
          </span>
          <span class="btn btn-sm join">Join</span>
        </div>
      </div>
    </div>
  </div>
</div>

<style>
  .mock-root, .group { display: flex; flex-direction: column; gap: 14px; }
  .group + .group { margin-top: 12px; }
  .discord { background: #5865f2; color: #fff; }
  .discord:hover { background: #5865f2; filter: brightness(1.1); }
  .who { display: flex; align-items: center; gap: 12px; }
  .names { display: flex; flex-direction: column; min-width: 0; flex: 1; font-size: 13px; }
  .who b { font-size: 14px; }
  .count { font-size: 13px; }
  /* As PresenceSetting draws its boxes. */
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check.off { opacity: 0.55; cursor: default; }
  /* The box, and beside it what it puts on the profile. */
  .profile { display: flex; align-items: flex-start; gap: 20px; }
  .profile .check { flex: 1; min-width: 0; }
  .seen { flex: none; width: 270px; display: flex; flex-direction: column; gap: 6px; }
  .activity { display: flex; align-items: center; gap: 10px; padding: 10px 12px; border-radius: var(--radius-sm); background: var(--bg); border: 1px solid var(--border); }
  .app { flex: none; display: grid; place-items: center; width: 36px; height: 36px; border-radius: 10px; background: var(--surface-2); }
  .app :global(.text) { display: none; }
  .kicker { font-size: 10px; font-weight: 600; letter-spacing: 0.03em; white-space: nowrap; text-transform: uppercase; color: var(--muted); }
  .join { cursor: default; }
</style>
