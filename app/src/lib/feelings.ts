// What an alien feels and how it is wired: the seven feelings a bubble can carry, the five
// temperament traits with what each step does here, the presets, the title a temperament earns and
// the tint a member puts around their bubbles. The rules live in `mosh_core` (`chatter::Feeling`,
// `temper`); this module has no Svelte or Tauri imports, so `node --test` runs `feelings.test.ts`.

/** `mosh_core::chatter::Feeling`'s names, `plain` first. A bubble with no feeling is plain. */
export type FeelingName = "plain" | "excited" | "chill" | "smug" | "confused" | "wholesome" | "weird";

export interface FeelingInfo {
  name: FeelingName;
  /** What the menu, the chip and a screen reader say. */
  label: string;
  /** The badge, as the inner markup of a 16 x 16 SVG that paints with `currentColor`. Empty for
   * plain. These are constants this module writes: nothing from a peer ever reaches them. */
  glyph: string;
  /** A made-up line the specimens and the menu preview show. */
  sample: string;
}

export const FEELINGS: readonly FeelingInfo[] = [
  { name: "plain", label: "Plain", glyph: "", sample: "Next track. Brace your tentacles." },
  {
    name: "excited",
    label: "Excited",
    glyph: '<path d="M8 1.2 L9.7 6.3 L14.8 8 L9.7 9.7 L8 14.8 L6.3 9.7 L1.2 8 L6.3 6.3 Z" fill="currentColor"/>',
    sample: "NEW SONG!! Antennae at max!",
  },
  {
    name: "chill",
    label: "Chill",
    glyph: '<path d="M1.5 9.5 C3.5 5.5 5.5 5.5 7.6 9.2 S11.6 12.6 14.5 7.2" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>',
    sample: "Mm. Nice and floaty.",
  },
  {
    name: "smug",
    label: "Smug",
    glyph: '<path d="M2.2 9.2 Q7.5 13 13.8 5.8" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round"/><circle cx="13.6" cy="4.2" r="1.5" fill="currentColor"/>',
    sample: "Bold pick. I'll allow it.",
  },
  {
    name: "confused",
    label: "Confused",
    glyph: '<path d="M5.2 5.6 C5.2 3.6 6.5 2.6 8 2.6 C9.6 2.6 10.8 3.6 10.8 5.1 C10.8 6.9 8 7.4 8 9.6" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round"/><circle cx="8" cy="13" r="1.4" fill="currentColor"/>',
    sample: "Wait. Which one is the bass?",
  },
  {
    name: "wholesome",
    label: "Wholesome",
    glyph: '<path d="M8 14.2 C2 9.7 1.3 6.5 2.9 4.4 C4.5 2.3 7 3 8 4.9 C9 3 11.5 2.3 13.1 4.4 C14.7 6.5 14 9.7 8 14.2 Z" fill="currentColor"/>',
    sample: "You picked a good one, friend.",
  },
  {
    name: "weird",
    label: "Weird",
    glyph: '<path d="M8.0 8.0 L8.1 8.1 L8.2 8.2 L8.2 8.4 L8.0 8.6 L7.7 8.7 L7.3 8.7 L7.0 8.4 L6.7 8.0 L6.7 7.4 L6.9 6.9 L7.3 6.4 L8.0 6.1 L8.8 6.1 L9.6 6.4 L10.2 7.1 L10.6 8.0 L10.5 9.0 L10.0 10.0 L9.2 10.8 L8.0 11.2 L6.7 11.1 L5.5 10.5 L4.6 9.4 L4.2 8.0 L4.3 6.5 L5.1 5.1 L6.3 4.0 L8.0 3.5 L9.8 3.7 L11.4 4.6 L12.6 6.1 L13.1 8.0 L12.9 10.0 L11.8 11.8 L10.1 13.2 L8.0 13.8 L5.7 13.5 L3.7 12.3 L2.2 10.4 L1.6 8.0" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>',
    sample: "My left antenna hums in C.",
  },
];

export const FEELING_NAMES: readonly FeelingName[] = FEELINGS.map((f) => f.name);

export const feelingInfo = (name: FeelingName): FeelingInfo => FEELINGS.find((f) => f.name === name) ?? FEELINGS[0];

/** A feeling this build does not know reads as plain, as the Rust side reads an unknown byte. */
export function safeFeeling(name: unknown): FeelingName {
  return FEELINGS.some((f) => f.name === name) ? (name as FeelingName) : "plain";
}

/** The words a guess listens for, per feeling, in the order they win. `why` is for the help text. */
const GUESSES: readonly { feeling: FeelingName; re: RegExp; why: string }[] = [
  { feeling: "wholesome", re: /[❤♥💜💖🥰🤗]|<3|\b(love|thanks?|thank you|aww+|proud of you)\b/iu, why: "a heart, love, thanks, aww" },
  { feeling: "confused", re: /\?{2,}|\?!|!\?|[🤔😕🤨]|\b(huh|confused|wdym|no idea|idk|wait what)\b/iu, why: "??, ?!, huh, idk" },
  { feeling: "weird", re: /[🌀👁🦑🤪]|\b(weird|strange|cursed|bzz+t|glorp|blorp|uwu)\b/iu, why: "weird, cursed, glorp, 🌀" },
  { feeling: "smug", re: /[😏😎]|\b(heh|called it|told you|obviously|as expected)\b/iu, why: "😏, heh, called it, obviously" },
  { feeling: "excited", re: /!!|[🔥🎉🙌🤩]|\b(banger|let'?s go|yes{2,}|omg)\b|\b[A-Z]{4,}\b/u, why: "!!, a word in capitals, banger, let's go" },
  { feeling: "chill", re: /\.\.\.|…|[😌🌙]|\b(chill|vibes?|mm+|cozy)\b/iu, why: "…, chill, vibe, mm" },
];

/** What the say box's chip shows while it is on auto: a guess from the punctuation, the capitals,
 * the emoji and a few words, else plain. It runs on the sender only, and the pick travels with the
 * words, so no peer ever guesses. */
export function guess(text: string): FeelingName {
  return GUESSES.find((g) => g.re.test(text))?.feeling ?? "plain";
}

/** What `guess` listens for, as one sentence for the menu. */
export const GUESS_HELP = `${GUESSES.map((g) => `${feelingInfo(g.feeling).label} for ${g.why}`).join("; ")}; else Plain.`;

// ---------------------------------------------------------------------------------------------
// Temperament.

/** A step of a trait, 0 to 4. Step 2 is what the app did before temperaments. */
export type Step = 0 | 1 | 2 | 3 | 4;
export const STEPS: readonly Step[] = [0, 1, 2, 3, 4];
export const MID: Step = 2;

export type TraitKey = "chatty" | "excitable" | "easy" | "party" | "sass";
export type Temperament = Record<TraitKey, Step>;

export const DEFAULT_TEMPERAMENT: Temperament = { chatty: 2, excitable: 2, easy: 2, party: 2, sass: 2 };

/** `mosh_core::temper::Temperament::from_chatter`'s inverse, for a file an older build wrote: a
 * step this build does not know reads as the middle one. */
export function safeStep(n: unknown): Step {
  return n === 0 || n === 1 || n === 2 || n === 3 || n === 4 ? n : MID;
}

/** A line weight, as a multiplier a person reads: ×¼ is 0.25. */
const MUL = [0.25, 0.5, 1, 2, 4];
const times = (n: number) => `×${n}`;
/** How far this alien sways while it dances, as a multiple of the sway before Party existed. */
export const SWAY: readonly number[] = [0.3, 0.65, 1, 1.45, 1.9];
/** The sway of the member's Party step. */
export const swayOf = (party: Step): number => SWAY[party];

/** The chance of each step as the Rust side draws it: `mosh_core::temper` per mille, here in %. */
const SONG_ODDS = [0, 15, 30, 45, 60];
const CUE_ODDS = [0, 6, 12, 20, 30];
const GAP_MIN = [0, 8, 5, 3, 2];
const REPLY_ODDS = [0, 10, 20, 32, 45];

export interface Trait {
  key: TraitKey;
  name: string;
  /** What it touches, in a few words. */
  what: string;
  /** The five steps, lowest first. */
  steps: readonly [string, string, string, string, string];
  /** Which of the alien's behaviours this trait drives. */
  drives: string;
  /** What `step` does here, as one sentence with the numbers the app uses. */
  at(step: Step): string;
  /** For `titleOf`: an adjective per step, null where the step earns none. */
  adj: readonly (string | null)[];
  /** For `titleOf`: a noun at the ends, null where the step earns none. */
  noun: readonly (string | null)[];
}

export const TRAITS: readonly Trait[] = [
  {
    key: "chatty",
    name: "Chatty",
    what: "Quips and answers",
    steps: ["Silent", "Shy", "Rare", "Chatty", "Lively"],
    drives: "How often it quips and answers on its own. The room's floor still caps every alien.",
    at: (v) =>
      v === 0
        ? "Never speaks on its own, and hides the other aliens' quips and answers here. Typed words still show."
        : `Quips on ${SONG_ODDS[v]}% of new songs and ${CUE_ODDS[v]}% of other cues, at most once in ${GAP_MIN[v]} min. Answers ${REPLY_ODDS[v]}% of bubbles.`,
    adj: ["silent", "quiet", null, "chatty", "talkative"],
    noun: ["quiet one", null, null, null, "chatterbox"],
  },
  {
    key: "excitable",
    name: "Excitable",
    what: "Which feelings",
    steps: ["Mellow", "Calm", "Even", "Perky", "Hyper"],
    drives: "How often its quips come out excited, and how often chill.",
    at: (v) =>
      v === 2
        ? "Excited and chill lines come up evenly."
        : `Excited lines ${times(MUL[v])}, chill lines ${times(MUL[4 - v])}.`,
    adj: ["mellow", "calm", null, "perky", "hyper"],
    noun: ["drifter", null, null, null, "live wire"],
  },
  {
    key: "easy",
    name: "Easy to win",
    what: "Bobs along",
    steps: ["Picky", "Choosy", "Open", "Easy", "Loves everything"],
    drives: "When the room's love for the song on stage wins it over, so it bobs along, though it does not love it itself.",
    at: (v) =>
      [
        "Never bobs along to a song it does not love itself.",
        "Bobs along only when every other member loves the song, and at least two others are in the room.",
        "Bobs along when two in three of the others love the song.",
        "Bobs along when half of the others love the song.",
        "Bobs along as soon as any one other member loves the song.",
      ][v],
    adj: ["picky", "choosy", null, "easygoing", "starry-eyed"],
    noun: ["critic", null, null, null, "superfan"],
  },
  {
    key: "party",
    name: "Party",
    what: "How hard it dances",
    steps: ["Wallflower", "Swayer", "Groover", "Dancer", "Party animal"],
    drives: "How far it sways when it dances, in the room and in this sheet.",
    at: (v) =>
      [
        "Barely sways, a third as far as before.",
        "Sways softly, about two thirds as far as before.",
        "Sways as far as before.",
        "Sways about half as far again.",
        "Sways almost twice as far.",
      ][v],
    adj: ["still", "swaying", null, "dancing", "wild"],
    noun: ["wallflower", null, null, null, "party animal"],
  },
  {
    key: "sass",
    name: "Sass",
    what: "Which lines",
    steps: ["Sweet", "Kind", "Even", "Cheeky", "Sassy"],
    drives: "Whether its quips lean sweet or sassy.",
    at: (v) =>
      v === 2
        ? "Smug, weird and wholesome lines come up evenly."
        : `Smug and weird lines ${times(MUL[v])}, wholesome lines ${times(MUL[4 - v])}.`,
    adj: ["sweet", "kind", null, "cheeky", "sassy"],
    noun: ["sweetheart", null, null, null, "diva"],
  },
];

export const trait = (key: TraitKey): Trait => TRAITS.find((t) => t.key === key) as Trait;

export interface Preset {
  /** The test id's tail and the name: "even", "hype". */
  id: string;
  label: string;
  steps: Temperament;
}

const set = (chatty: Step, excitable: Step, easy: Step, party: Step, sass: Step): Temperament => ({ chatty, excitable, easy, party, sass });

export const PRESETS: readonly Preset[] = [
  { id: "even", label: "Even", steps: set(2, 2, 2, 2, 2) },
  { id: "chill", label: "Chill", steps: set(1, 0, 3, 1, 1) },
  { id: "hype", label: "Hype", steps: set(4, 4, 4, 4, 2) },
  { id: "diva", label: "Diva", steps: set(3, 3, 0, 3, 4) },
  { id: "shy", label: "Shy", steps: set(0, 1, 2, 0, 1) },
];

/** Five steps drawn at random. `rand` returns a number in [0, 1). */
export function randomTemperament(rand: () => number): Temperament {
  const step = () => Math.min(4, Math.floor(rand() * 5)) as Step;
  return set(step(), step(), step(), step(), step());
}

export const sameTemperament = (a: Temperament, b: Temperament): boolean => TRAITS.every((t) => a[t.key] === b[t.key]);

/** The noun comes from the first of these traits at an end, the adjective from the trait furthest
 * from the middle after it. */
const NOUN_ORDER: readonly TraitKey[] = ["party", "sass", "excitable", "easy", "chatty"];
const ADJ_ORDER: readonly TraitKey[] = ["chatty", "excitable", "sass", "easy", "party"];

/** A short title for a temperament: "A chatty party animal", "A quiet drifter". All middle steps is
 * "An even-tempered alien". */
export function titleOf(t: Temperament): string {
  const dev = (k: TraitKey) => Math.abs(t[k] - MID);
  const nk = NOUN_ORDER.find((k) => dev(k) === 2);
  const noun = nk ? (trait(nk).noun[t[nk]] ?? "alien") : "alien";
  const ak = [...ADJ_ORDER].sort((a, b) => dev(b) - dev(a)).find((k) => k !== nk && dev(k) > 0);
  if (!nk && !ak) return "An even-tempered alien";
  const words = `${ak ? `${trait(ak).adj[t[ak]]} ` : ""}${noun}`;
  return `${/^[aeiou]/.test(words) ? "An" : "A"} ${words}`;
}

/** The five step names, in the traits' order: "Chatty · Perky · Open · Dancer · Cheeky". */
export const summary = (t: Temperament): string => TRAITS.map((tr) => tr.steps[t[tr.key]]).join(" · ");

/** Whether the room has won this alien over: it bobs along to a song its own member does not love
 * when enough of the others do. `loving` of `others` other members love the song on stage. */
export function wonOver(easy: Step, loving: number, others: number): boolean {
  if (others <= 0 || loving <= 0) return false;
  switch (easy) {
    case 0:
      return false;
    case 1:
      return others >= 2 && loving >= others;
    case 2:
      return loving * 3 >= others * 2;
    case 3:
      return loving * 2 >= others;
    default:
      return true;
  }
}

// ---------------------------------------------------------------------------------------------
// The feeling shares and the tint.

/** What `temper_preview` returns: how a new song's quips split by feeling, and one drawn line. */
export interface Preview {
  shares: Partial<Record<FeelingName, number>>;
  line: { text: string; feeling: FeelingName };
}

/** The line Try it shows while the backend cannot draw one. */
export const PLACEHOLDER_LINE: Preview["line"] = { text: "New song! Recalibrating my antennae.", feeling: "excited" };

/** The shares to draw as a bar: the feelings in menu order that hold at least half a percent,
 * scaled to add up to one. */
export function shareBar(shares: Preview["shares"]): { feeling: FeelingName; share: number }[] {
  const kept = FEELINGS.map((f) => ({ feeling: f.name, share: Math.max(0, shares[f.name] ?? 0) })).filter((s) => s.share >= 0.005);
  const sum = kept.reduce((a, s) => a + s.share, 0);
  return sum > 0 ? kept.map((s) => ({ feeling: s.feeling, share: s.share / sum })) : [];
}

export type Finish = "none" | "outline" | "glow" | "shine";
export type TintColor = "alien" | "lemon" | "cyan" | "pink" | "lime" | "white" | "rainbow";
export interface Tint {
  finish: Finish;
  color: TintColor;
}

export const DEFAULT_TINT: Tint = { finish: "none", color: "alien" };

export const FINISHES: readonly { value: Finish; label: string }[] = [
  { value: "none", label: "None" },
  { value: "outline", label: "Outline" },
  { value: "glow", label: "Glow" },
  { value: "shine", label: "Shine" },
];

export const TINT_COLORS: readonly { value: TintColor; label: string }[] = [
  { value: "alien", label: "Your alien" },
  { value: "lemon", label: "Lemon" },
  { value: "cyan", label: "Cyan" },
  { value: "pink", label: "Pink" },
  { value: "lime", label: "Lime" },
  { value: "white", label: "White" },
  { value: "rainbow", label: "Rainbow" },
];

export const finishLabel = (f: Finish): string => FINISHES.find((x) => x.value === f)?.label ?? "None";
export const tintLabel = (c: TintColor): string => TINT_COLORS.find((x) => x.value === c)?.label ?? "Your alien";

/** One line for Settings: "Bubble tint: Outline, lemon." */
export const tintSummary = (t: Tint): string =>
  t.finish === "none" ? "No bubble tint." : `Bubble tint: ${finishLabel(t.finish)}, ${tintLabel(t.color).toLowerCase()}.`;
