// Journey I: the app hosts, and two `mosh join` guests, bo and cy, bring their aliens. Every alien
// draws 400 for each choice (MOSH_E2E_ROLL=400 here, --chatter-roll 400 there), under Lively's odds
// for a quip about a new song and for an answer and over them for any other cue, so each one wants
// to quip at every new song and to answer every quip, and only the host's floor and each alien's
// own gaps keep the room quiet. The app
// queues a short tone __TRACKS__ times in Queue mode, so the song changes every few seconds.
// A watcher logs each song change, and each bubble and reaction the member list shows, with its
// time in ms since the script started; timeline.py draws them. It never logs what a bubble says.
// verify.sh replaces __TRACK__ with the tone's path and __TRACKS__ with how many to queue.
(async () => {
  const t0 = Date.now();
  const at = () => Date.now() - t0;
  async function until(fn, ms) {
    const end = Date.now() + ms;
    for (let v; Date.now() < end; await sleep(100)) if ((v = fn())) return v;
    throw new Error("timeout waiting for " + fn.toString().slice(6, 90));
  }
  const timers = [];
  try {
    await wait("name-input");
    if (await refuseDuringDiscordShare()) return;
    await report("LOBBY");
    await sleep(1500);
    // Settings, Profile, the temperament sheet: Chatty at Lively quips at most once in 2 minutes,
    // Rare once in 5.
    await click("settings-button");
    await click("settings-tab-profile");
    await click("settings-temper-open");
    const chatty = await wait("temper-trait-chatty");
    await type("temper-trait-chatty", "4");
    let s = (await invoke("get_settings")).settings;
    for (let i = 0; i < 50 && s.chatter !== "lively"; i++) { await sleep(100); s = (await invoke("get_settings")).settings; }
    await report("CHATTER level=" + s.chatter + " bubbles=" + s.bubbles + " chatty=" + s.temperament.chatty + " slider=" + chatty.value);
    await sleep(2500);
    // Escape, as the browser does it on a modal dialog: `cancel`, then close.
    const sheet = q("temper-sheet");
    if (sheet.dispatchEvent(new Event("cancel", { cancelable: true })) && sheet.open) sheet.close();
    await sleep(300);
    await click("settings-close");
    await type("name-input", "ada");
    await click("host-button");
    await wait("copy-invite", 30000);
    // This link lets the guests straight in.
    await report("TICKET " + (await invoke("e2e_invite_link", { approval: false })));

    // What the member list shows, every 100 ms. Bubbles and reactions carry the room's id.
    const seen = new Set();
    const look = () => {
      for (const b of document.querySelectorAll('[data-testid^="bubble-"][data-id]')) {
        if (seen.has("b" + b.dataset.id)) continue;
        seen.add("b" + b.dataset.id);
        void report(`BUBBLE t=${at()} id=${b.dataset.id} from=${b.dataset.testid.slice(7)} kind=${b.dataset.kind}`);
      }
      for (const p of document.querySelectorAll('[data-testid^="pop-"][data-id]')) {
        if (seen.has("p" + p.dataset.id)) continue;
        seen.add("p" + p.dataset.id);
        void report(`POP t=${at()} id=${p.dataset.id} from=${p.dataset.testid.slice(4)} reaction=${p.dataset.reaction}`);
      }
      // A scene, such as the flyby, plays on the sender's saucer and pops no badge.
      for (const s of document.querySelectorAll('[data-testid="saucer"][data-member]')) {
        const r = s.dataset.react ?? "";
        if (r === (playing.get(s.dataset.member) ?? "")) continue;
        playing.set(s.dataset.member, r);
        if (r) void report(`REACTED t=${at()} from=${s.dataset.member} reaction=${r}`);
      }
    };
    const playing = new Map();
    timers.push(setInterval(look, 100));
    // What the stage plays, every 250 ms: in Queue mode, the head of the queue. A new head is a new
    // song, and no head after one is an empty stage.
    let head, busy = false, emptied = false;
    timers.push(setInterval(async () => {
      if (busy) return;
      busy = true;
      try {
        const r = (await invoke("current_room"))?.room;
        if (!r || r.mode.kind !== "queue") return;
        const now = r.queue[0]?.id ?? null;
        if (now !== null && now !== head) await report(`CUE t=${at()} kind=songChange entry=${now}`);
        if (now === null && head != null) { await report(`CUE t=${at()} kind=stageEmpty`); emptied = true; }
        head = now;
      } finally { busy = false; }
    }, 250));

    await wait("member-2", 60000);
    const room = (await invoke("current_room")).room;
    await report("MEMBERS " + room.members.map((m) => m.idx + ":" + m.name).join(","));
    await sleep(3000);
    const failed = await invoke("enqueue_files", { paths: Array(__TRACKS__).fill("__TRACK__") });
    await report("QUEUED failed=" + failed.length);
    await click("mode-queue");

    // verify.sh screenshots the window after each of these lines.
    const shown = (sel) => document.querySelector(sel);
    const quip = await until(() => shown('[data-testid^="bubble-"][data-kind="quip"]'), 20000);
    await report("QUIP from=" + quip.dataset.testid.slice(7));
    const reply = await until(() => shown('[data-testid^="bubble-"][data-kind="reply"]'), 20000);
    await report("REPLY from=" + reply.dataset.testid.slice(7));
    await sleep(2500);
    // Words from the say box under the app's own row.
    await type("say-input", "hello from ada 👋");
    await click("say-send");
    const words = await until(() => shown('[data-testid="bubble-0"][data-kind="words"]'), 5000);
    await report("WORDS shown=" + !!words + " cleared=" + (q("say-input").value === "") + " bdi=" + !!words.querySelector("bdi"));
    await sleep(2500);
    // The picker by keyboard: it opens on the first reaction, End goes to the last, and one step
    // left is the tractor beam. Enter on a focused button clicks it.
    await click("react-open");
    await wait("reaction-picker", 5000);
    const first = document.activeElement?.dataset.testid;
    const key = (k) => document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
    key("End");
    key("ArrowLeft");
    await report("PICKER first=" + first + " focus=" + document.activeElement?.dataset.testid + " expanded=" + q("react-open").getAttribute("aria-expanded"));
    await sleep(2500);
    // The beam once the words have gone, so the shot shows it alone.
    await until(() => !shown('[data-testid="bubble-0"]'), 9000);
    document.activeElement.click();
    const mine = () => document.querySelector('[data-testid="saucer"][data-member="0"]');
    await until(() => mine()?.dataset.react === "tractorBeam", 5000);
    await sleep(700);
    await report("BEAM react=" + mine()?.dataset.react + " picker=" + !!q("reaction-picker") + " focus=" + document.activeElement?.dataset.testid);
    await sleep(3000);
    await click("react-open");
    await click("react-comet");
    await until(() => shown('[data-testid="pop-0"][data-reaction="comet"]'), 5000);
    await report("COMET");

    // The rest of the queue, then time for an answer to anything said last.
    await until(() => emptied, 150000);
    await sleep(10000);
    look();
    const st = await invoke("stats");
    await report("HUSHED " + st.drops.bubblesHushed + " drops=" + JSON.stringify(st.drops));
    await report("EXIT 0");
  } catch (e) { await report("FAIL " + e.message); await report("EXIT 1"); }
  finally { for (const t of timers) clearInterval(t); }
})();
