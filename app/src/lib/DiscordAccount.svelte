<script lang="ts">
  import { tick } from "svelte";
  import { friendsLine, initial } from "./account";
  import { store } from "./store.svelte";

  const account = $derived(store.discordAccount);
  const waiting = $derived(account.kind === "signingIn");
  const notice = $derived(account.kind === "signedIn" ? account.notice : null);

  let root: HTMLElement;
  const button = (id: string) => root.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`);

  // Signing in disables or removes the button that was pressed, and so do Cancel and Sign out. The
  // focus it leaves behind goes to what replaced it, unless the user has moved on.
  async function refocus(...ids: string[]) {
    await tick();
    // Settings may have closed while the browser was open.
    if (!root?.isConnected) return;
    const on = document.activeElement;
    if (on && on !== document.body && on !== root.closest("dialog") && !(on as HTMLButtonElement).disabled) return;
    for (const id of ids) {
      const to = button(id);
      if (to && !to.disabled) return to.focus();
    }
  }

  async function signIn() {
    const done = store.signInDiscord();
    await refocus("discord-cancel");
    await done;
    await refocus("discord-sign-out", "discord-sign-in");
  }

  async function signOut() {
    await store.signOutDiscord();
    await refocus("discord-sign-in");
  }
</script>

<!-- The first group of the Discord category in Settings.svelte. -->
<div class="group" role="group" aria-labelledby="settings-group-account" data-testid="discord-account" bind:this={root}>
  <h4 id="settings-group-account" class="card-title">Account</h4>

  {#if account.kind === "signedIn"}
    <div class="who">
      {#if account.picture}
        <img class="face" src={account.picture} width="40" height="40" alt="" />
      {:else}
        <span class="face initial" aria-hidden="true">{initial(account.name)}</span>
      {/if}
      <span class="names">
        <b class="trunc"><bdi>{account.name}</bdi></b>
        <span class="help trunc"><bdi>{account.handle}</bdi></span>
      </span>
      <button type="button" class="btn btn-sm" data-testid="discord-sign-out" onclick={() => void signOut()}>Sign out</button>
    </div>
    {#if account.friends !== null}
      <p class="count" data-testid="discord-friends">{friendsLine(account.friends)}</p>
    {:else}
      <div class="setting">
        <p>Discord shared your profile and no friends list.</p>
        <div><button type="button" class="btn btn-sm" data-testid="discord-ask-again" onclick={() => void signIn()}>Ask Discord again</button></div>
      </div>
    {/if}
  {:else}
    <div><button type="button" class="btn discord" data-testid="discord-sign-in" disabled={waiting} onclick={() => void signIn()}>Sign in with Discord</button></div>
  {/if}

  <!-- The status line stays in the page while empty, so a screen reader hears it when it fills. -->
  <div class="said" class:empty={!waiting && !store.discordError && !notice}>
    <p class="status" class:error={!waiting && !!store.discordError} role="status" data-testid="discord-status">{#if waiting}Waiting for Discord in your browser…{:else if store.discordError}<bdi>{store.discordError}</bdi>{:else if notice}{notice}{/if}</p>
    {#if waiting}
      <button type="button" class="btn btn-sm" data-testid="discord-cancel" onclick={() => void store.cancelDiscordSignIn()}>Cancel</button>
    {/if}
  </div>

  {#if account.kind !== "signedIn"}
    <div class="setting">
      <p class="help">Signing in shares your Discord username and avatar with AudioMosh, and lets it see your friends list.</p>
      <p class="help">Your browser opens Discord, which asks you first. AudioMosh never sees your password.</p>
    </div>
  {/if}
</div>

<style>
  .group { display: flex; flex-direction: column; gap: 14px; margin-bottom: 12px; font-size: 13px; }
  /* Discord's blurple. White on it is 4.6:1, so hover darkens it: a lighter fill would fail. */
  .discord { background: #5865f2; color: #fff; }
  .discord:hover:not(:disabled) { background: #4752c4; }
  .who { display: flex; align-items: center; gap: 12px; }
  .face { flex: none; border-radius: 50%; object-fit: cover; }
  .initial { display: grid; place-items: center; width: 40px; height: 40px; background: var(--control); color: var(--text); font-size: 17px; font-weight: 600; }
  .names { display: flex; flex-direction: column; min-width: 0; flex: 1; }
  .names b { font-size: 14px; }
  .said { display: flex; align-items: center; gap: 12px; }
  .said.empty { position: absolute; }
  .status { overflow-wrap: anywhere; min-width: 0; }
  .status.error { color: var(--red-text); }
</style>
