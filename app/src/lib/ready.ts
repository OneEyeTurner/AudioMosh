const QUEUE_SOURCE = 255;

export interface Key { member: number; source: number }
export interface ReadyView {
  me: number;
  mode: { kind: string; turnMs?: number };
  stage: Key | null;
  /** Every seat, in Multi. */
  seats: { key: Key }[];
  members: { idx: number; name: string; away: boolean; vote: Key | null; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number }[];
}

export type Mark = { kind: "votes"; n: number } | { kind: "turn"; n: number } | { kind: "place"; n: number } | { kind: "seat"; n: number } | null;
export type State = "stage" | "next" | "live" | null;
export type Play =
  | { kind: "take"; disabled: boolean; name: string; title: string }
  | { kind: "vote"; pressed: boolean; disabled: boolean; name: string; title: string }
  /** Join, Swap in or Leave on my own source in Multi. `JoinButton` reads which from the seats. */
  | { kind: "seat"; name: string }
  | null;
export interface Track { id: number; place: number }
export interface Row {
  member: number;
  source: number;
  queue: boolean;
  mark: Mark;
  state: State;
  play: Play;
  tracks: Track[];
}

const same = (a: Key | null | undefined, m: number, s: number) => !!a && a.member === m && a.source === s;

const personal = (mode: string) => mode === "open" || mode === "elected";

function rotation(v: ReadyView): Key[] {
  const out: Key[] = [];
  for (const m of [...v.members].sort((a, b) => a.idx - b.idx)) {
    if (m.away) continue;
    const ids = m.sources.map((s) => s.id).filter((id) => id !== QUEUE_SOURCE);
    if (ids.length) out.push({ member: m.idx, source: Math.min(...ids) });
  }
  return out;
}

function nextKey(v: ReadyView): Key | null {
  let next: Key | null = null;
  if (v.mode.kind === "roundRobin" && v.stage) {
    const turns = rotation(v);
    const after = v.stage.member;
    next = turns.find((k) => k.member > after) ?? turns[0] ?? null;
  } else if (v.mode.kind === "queue") {
    const e = v.queue[1];
    next = e ? { member: e.owner, source: QUEUE_SOURCE } : null;
  }
  return next && !same(v.stage, next.member, next.source) ? next : null;
}

export function readyRows(v: ReadyView): Row[] {
  const mode = v.mode.kind;
  const turns = mode === "roundRobin" ? rotation(v) : [];
  const next = nextKey(v);
  const rows: Row[] = [];
  for (const m of v.members) {
    const mine = m.idx === v.me;
    const sources = m.sources.filter((s) => s.id !== QUEUE_SOURCE).map((s) => ({ id: s.id, label: s.label }));
    const owned = v.queue.filter((e) => e.owner === m.idx);
    const hasQueue = (personal(mode) || mode === "queue" || mode === "multi") && owned.length > 0;
    const entries = [...sources.map((s) => ({ ...s, queue: false })), ...(hasQueue ? [{ id: QUEUE_SOURCE, label: "", queue: true }] : [])];
    for (const s of entries) {
      const queue = s.queue;
      const seat = mode === "multi" ? v.seats.findIndex((x) => same(x.key, m.idx, s.id)) + 1 : 0;
      const onStage = mode === "multi" ? seat > 0 : same(v.stage, m.idx, s.id);
      const away = queue && m.away;
      const what = !queue ? s.label : mine ? "your queue" : `${m.name}'s queue`;
      let play: Play = null;
      if (mode === "open") {
        const name = !queue ? `Put ${what} on stage` : mine ? "Put your queue on stage" : `Put ${what} on stage`;
        play = { kind: "take", disabled: onStage || away, name, title: away ? `${m.name} is away` : "Put on stage" };
      } else if (mode === "elected") {
        const voted = same(v.members.find((x) => x.idx === v.me)?.vote, m.idx, s.id);
        play = {
          kind: "vote",
          pressed: voted,
          disabled: away && !voted,
          name: `Vote for ${what}`,
          title: away ? `${m.name} is away` : voted ? "Remove vote" : "Vote",
        };
      } else if (mode === "multi" && mine) {
        play = { kind: "seat", name: what };
      }
      let mark: Mark = null;
      if (mode === "elected") mark = { kind: "votes", n: v.members.filter((x) => same(x.vote, m.idx, s.id)).length };
      else if (mode === "roundRobin") {
        const turn = turns.findIndex((k) => same(k, m.idx, s.id));
        if (turn >= 0) mark = { kind: "turn", n: turn + 1 };
      } else if (mode === "queue" && queue) {
        mark = { kind: "place", n: v.queue.findIndex((e) => e.owner === m.idx) + 1 };
      } else if (seat > 0) {
        mark = { kind: "seat", n: seat };
      }
      const state: State = onStage ? "stage" : same(next, m.idx, s.id) ? "next" : queue ? null : "live";
      const tracks = queue
        ? owned.map((e, i) => ({ id: e.id, place: mode === "queue" ? v.queue.indexOf(e) + 1 : i + 1 }))
        : [];
      rows.push({ member: m.idx, source: s.id, queue, mark, state, play, tracks });
    }
  }
  return rows;
}
