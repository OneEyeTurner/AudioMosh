<script lang="ts">
  import { store } from "./store.svelte";
  import { MAX_NAME_CHARS, NAME_RULE, plausibleName } from "./settings";

  let draft = $state(store.settings.name);
  let error = $state("");
  let typing = false;
  // A name saved elsewhere, by entering a room or by a reset, shows here unless the user is typing.
  $effect(() => {
    const saved = store.settings.name;
    if (!typing) draft = saved;
  });

  async function commit() {
    const n = draft.trim();
    if (n === store.settings.name) {
      draft = n;
      error = "";
      return;
    }
    if (n && !plausibleName(n)) {
      error = NAME_RULE;
      return;
    }
    error = (await store.saveName(n)) ?? "";
    if (!error) draft = store.settings.name;
  }
</script>

<div class="setting">
  <label class="setting-label" for="settings-name">Your name</label>
  <input
    id="settings-name"
    class="input"
    data-testid="settings-name"
    bind:value={draft}
    maxlength={MAX_NAME_CHARS}
    autocomplete="off"
    spellcheck="false"
    aria-invalid={error ? "true" : undefined}
    aria-describedby={error ? "settings-name-error settings-name-help" : "settings-name-help"}
    onfocus={() => (typing = true)}
    onblur={() => {
      // A save that failed while the field had focus leaves the saved name to show.
      typing = false;
      if (!error) draft = store.settings.name;
    }}
    onchange={commit}
  />
  {#if error}<p class="field-error" id="settings-name-error" role="alert" data-testid="settings-name-error"><bdi>{error}</bdi></p>{/if}
  <p class="help" id="settings-name-help">The lobby fills this in when you host or join. Joining a room also saves the name you used. Leave it empty to use your computer's name.</p>
</div>
