<script lang="ts">
  import { store } from "./store.svelte";
  import { MODE_LABEL, QUEUE_SOURCE, fmtTurn } from "./util";
  import { queueRow } from "./spotlight";
  import { AIM, MENU_LABEL } from "./lasers";
  import Icon from "./Icon.svelte";
  import SayBox from "./SayBox.svelte";
  import TalkingAlien from "./TalkingAlien.svelte";
  import SourceRow from "./SourceRow.svelte";
  import { tick } from "svelte";
  import { hostMenuItems, transferConfirmLines } from "./transfer";

  const v = $derived(store.view!);
  const mode = $derived(v.mode);
  let confirming = $state<number | null>(null);
  let menuFor = $state<number | null>(null);
  let transferFor = $state<number | null>(null);
  /** The confirm's go button waits for the host's answer. The confirm closes when this member stops hosting. */
  let handingOver = $state(false);
  const hosting = $derived(v.me === v.host);

  const find = (testid: string) => document.querySelector<HTMLElement>(`[data-testid="${testid}"]`);
  const focusTo = async (testid: string) => { await tick(); find(testid)?.focus(); };
  const items = (idx: number) => [...document.querySelectorAll<HTMLElement>(`[data-menu="${idx}"] [role="menuitem"]`)];

  async function openMenu(idx: number, last = false) {
    menuFor = idx;
    await tick();
    const list = items(idx);
    (last ? list[list.length - 1] : list[0])?.focus();
  }
  function closeMenu(refocus: boolean) {
    const idx = menuFor;
    menuFor = null;
    if (refocus && idx !== null) void focusTo(`host-menu-${idx}`);
  }
  function crownKey(e: KeyboardEvent, idx: number) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      void openMenu(idx, e.key === "ArrowUp");
    }
  }
  function menuKey(e: KeyboardEvent, idx: number) {
    const list = items(idx);
    const at = list.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeMenu(true); }
    else if (e.key === "ArrowDown") { e.preventDefault(); list[(at + 1) % list.length]?.focus(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); list[(at - 1 + list.length) % list.length]?.focus(); }
    else if (e.key === "Home") { e.preventDefault(); list[0]?.focus(); }
    else if (e.key === "End") { e.preventDefault(); list[list.length - 1]?.focus(); }
    else if (e.key === "Tab") closeMenu(false);
  }
  function pickNow(idx: number) {
    menuFor = null;
    confirming = null;
    transferFor = idx;
    void focusTo(`transfer-go-${idx}`);
  }
  function pickNext(idx: number) {
    closeMenu(true);
    void store.setHeir(idx);
  }
  function cancelTransfer(idx: number) {
    transferFor = null;
    void focusTo(`host-menu-${idx}`);
  }
  async function handOver(idx: number) {
    if (handingOver) return;
    handingOver = true;
    if (await store.transferHost(idx)) return;
    // The toast says why. The member may have left, so its row may be gone too.
    handingOver = false;
    transferFor = null;
    await tick();
    (find(`host-menu-${idx}`) ?? document.getElementById("members-title"))?.focus();
  }
  $effect(() => { if (!hosting) { transferFor = null; menuFor = null; handingOver = false; } });
  // A hand-off can remove the control that had focus: move it to the list's heading.
  let seenHost = store.view?.host;
  $effect(() => {
    const host = store.view?.host;
    if (host === seenHost) return;
    seenHost = host;
    void tick().then(() => {
      const held = document.activeElement;
      if (!held || held === document.body || !held.isConnected) document.getElementById("members-title")?.focus({ preventScroll: true });
    });
  });
  const busy = $derived(new Map(store.busy.filter((b) => b.member !== v.me).map((b) => [b.member, b.menu])));
</script>

<svelte:window onclick={(e) => { if (menuFor !== null && !(e.target as Element).closest("[data-menu]")) menuFor = null; }} />

<section class="pane list" data-aim={AIM.members}>
  <h2 class="card-title" id="members-title" tabindex="-1">In the room <span class="num">{v.members.length}</span></h2>
  <!-- What the mode means for the buttons on the sources below. The header's switch shows the mode. -->
  <p class="rule" data-testid="room-mode" data-mode={mode.kind}>
    <span class="sr-only">{MODE_LABEL[mode.kind]} mode.</span>
    {#if mode.kind === "open"}Press <Icon name="stage" size={13} /><span class="sr-only">the Put on stage button</span> on any source to take the stage.
    {:else if mode.kind === "elected"}Vote with <Icon name="check" size={13} /><span class="sr-only">a source's Vote button</span>, one vote each. The most voted source takes the stage.
    {:else if mode.kind === "roundRobin"}Every <b class="num">{fmtTurn(mode.turnMs)}</b> the stage moves to the next member down this list.
    {:else}The stage plays the queue, each friend's songs in turn.{/if}
  </p>
  <ul class="members">
    {#each v.members as m (m.idx)}
      {@const queue = queueRow(v, m.idx)}
      <li class="member" data-testid={`member-${m.idx}`} data-aim={AIM.member(m.idx)}>
        <div class="head">
          <TalkingAlien member={m} />
          <span class="name trunc"><bdi>{m.name}</bdi>{#if m.lovesCurrent}<span class="sr-only">, loves the song on stage</span>{/if}{#if busy.has(m.idx)}{@const menu = busy.get(m.idx)!}<span class="sr-only">, {menu === "other" ? "in a menu" : `in ${MENU_LABEL[menu]}`}</span>{/if}</span>
          {#if m.idx === v.host}<span class="chip chip-host"><Icon name="crown" size={11} />Host</span>{/if}
          {#if m.idx === v.me}<span class="chip chip-you">You</span>{/if}
          {#if m.away}<span class="chip" data-testid={`away-${m.idx}`} title="Their connection dropped. The room keeps their place for a short while.">Reconnecting…</span>{/if}
          {#if m.idx === v.nextHost && v.me === v.host}<span class="chip" data-testid={`next-host-${m.idx}`} title="Hosts the room when you leave">Next host</span>{/if}
          {#if hosting && m.idx !== v.me}
            {@const menu = hostMenuItems(m, v.nextHost)}
            <span class="crown" data-menu={m.idx}>
              <button class="icon-btn" data-testid={`host-menu-${m.idx}`} aria-haspopup="menu" aria-expanded={menuFor === m.idx} aria-label={`Host options for ${m.name}`} title="Host options" onclick={() => (menuFor === m.idx ? closeMenu(false) : void openMenu(m.idx))} onkeydown={(e) => crownKey(e, m.idx)}><Icon name="crown" /></button>
              {#if menuFor === m.idx}
                <div class="menu card" role="menu" aria-label={`Host options for ${m.name}`} tabindex="-1" onkeydown={(e) => menuKey(e, m.idx)}>
                  {#each menu as item (item.kind)}
                    <button role="menuitem" tabindex="-1" class="item" data-testid={item.kind === "now" ? `make-host-${m.idx}` : `make-next-host-${m.idx}`} aria-disabled={item.disabled ? "true" : undefined} onclick={() => { if (!item.disabled) (item.kind === "now" ? pickNow : pickNext)(m.idx); }}>
                      <span class="label">{item.kind === "now" ? "Make host now" : "Make next host"}</span>
                      <span class="sub">
                        {#if item.disabled}{item.why}
                        {:else if item.kind === "now"}<bdi>{m.name}</bdi> hosts. You stay in the room.
                        {:else}Hosts the room when you leave.{/if}
                      </span>
                    </button>
                  {/each}
                </div>
              {/if}
            </span>
            <button class="icon-btn" data-testid={`kick-${m.idx}`} aria-label={`Kick ${m.name}`} title="Kick" onclick={() => { transferFor = null; confirming = m.idx; }}><Icon name="kick" /></button>
          {/if}
        </div>
        {#if m.idx === v.me}<SayBox />{/if}
        {#if confirming === m.idx}
          <div class="confirm" role="group" aria-label={`Confirm kicking ${m.name}`}>
            <span>Remove <bdi>{m.name}</bdi>?</span>
            <button class="btn btn-sm btn-danger solid" data-testid={`kick-confirm-${m.idx}`} onclick={() => { confirming = null; void store.kick(m.idx); }}>Kick</button>
            <button class="btn btn-sm" onclick={() => (confirming = null)}>Cancel</button>
          </div>
        {/if}
        {#if transferFor === m.idx && hosting}
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <div class="confirm transfer" role="group" aria-label={`Confirm handing the room to ${m.name}`} data-testid={`transfer-confirm-${m.idx}`} tabindex="-1" onkeydown={(e) => { if (e.key === "Escape") { e.stopPropagation(); cancelTransfer(m.idx); } }}>
            <ul class="lines">
              {#each transferConfirmLines(m.name, store.gate.knocks.map((k) => k.name), store.settings.discordPresence && store.settings.discordJoin) as line}
                <li>{line}</li>
              {/each}
            </ul>
            <div class="buttons">
              <button class="btn btn-sm btn-primary" data-testid={`transfer-go-${m.idx}`} aria-disabled={handingOver ? "true" : undefined} aria-busy={handingOver} onclick={() => void handOver(m.idx)}>{#if handingOver}Handing over…{:else}<span>Make <bdi>{m.name}</bdi> host</span>{/if}</button>
              <button class="btn btn-sm" disabled={handingOver} onclick={() => cancelTransfer(m.idx)}>Cancel</button>
            </div>
          </div>
        {/if}
        {#if m.sources.length || queue}
          <ul class="sources">
            {#each m.sources as s (s.id)}<SourceRow member={m} source={s} />{/each}
            {#if queue}<SourceRow member={m} source={{ id: QUEUE_SOURCE, label: queue.label, kind: "file" }} next={queue.next} />{/if}
          </ul>
        {:else}
          <p class="empty muted">Not sharing</p>
        {/if}
      </li>
    {/each}
  </ul>
  <!-- What the aliens say, read out politely and a little at a time (see `bubbles.ts`). -->
  <p class="sr-only" aria-live="polite" data-testid="bubble-said">{store.bubbleSaid}</p>
</section>

<style>
  .list { padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .rule { font-size: 13px; color: var(--muted); margin-top: -2px; }
  .rule :global(svg) { vertical-align: -2px; color: var(--text); }
  .rule b { color: var(--text); font-weight: 600; }
  .members { display: flex; flex-direction: column; gap: 6px; }
  .member { padding: 8px; border-radius: var(--radius-sm); background: var(--row); }
  .head { display: flex; align-items: center; gap: 8px; }
  .name { font-weight: 600; flex: 1; }
  .confirm { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin: 8px 0 2px; font-size: 13px; }
  .confirm span { flex: 1; min-width: 100px; }
  .crown { position: relative; display: inline-flex; }
  .menu { position: absolute; right: 0; top: calc(100% + 4px); z-index: 20; width: 188px; padding: 4px; display: flex; flex-direction: column; background: var(--surface); box-shadow: var(--shadow); }
  .item { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; padding: 7px 10px; border: 0; border-radius: var(--radius-sm); background: none; color: var(--text); text-align: left; cursor: pointer; font: inherit; }
  .item:hover, .item:focus-visible { background: var(--surface-2); }
  .item[aria-disabled="true"] { color: var(--muted); cursor: not-allowed; }
  .item .label { font-weight: 600; }
  .item .sub { font-size: 12px; color: var(--muted); }
  .transfer { flex-direction: column; align-items: stretch; }
  .transfer .lines { display: flex; flex-direction: column; gap: 3px; padding-left: 18px; list-style: disc; }
  .transfer .buttons { display: flex; gap: 8px; }
  .sources { margin-top: 6px; display: flex; flex-direction: column; gap: 2px; }
  .empty { padding: 4px 0 0 40px; font-size: 13px; }
</style>
