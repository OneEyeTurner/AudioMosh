## Why

<!-- The problem, who asked, and what the change is for. -->

## Show and tell

<!--
What a user sees or hears now, and why, in two or three sentences, like a section of a release page.
Then declare the shots that prove it in the show block below, one per line, `<file>: <caption>`.
For example:

```show
b-bars: the stage card while mosh host plays 440 Hz: the bars stand at the tone's band
c-repeat.webp: pressing Loop on the stage bar
c.gif: the whole queue journey
d-stages.svg: the stage's states over time, measured: 3 changes in 12 s
mermaid: how a knock reaches the host
```

A file is a gallery file of the proof job: the journey's letter or name, dashed words, then .png,
.gif, .webp, .webm or .svg (.png when left out). Pick the format by what it shows. Tested in a PR body
from the proof branch's raw URLs:
- .png: a still of the exact screen. The default. Shows inline.
- .webp: a short animation of one step. Shows inline and moves, much smaller than a GIF.
- .gif: an animation, where a WebP will not do. Shows inline and moves.
- .svg: a measured chart or a diagram. Shows inline; give it a width.
- .webm: a long recording. Does not play: GitHub strips <video> and shows a broken <img>, so put
  a .webp or .gif of it beside it and link the .webm.
- mermaid: a diagram GitHub draws from a ```mermaid block in this section. No file needed.
Before and after: the same shot from main's gallery beside this PR's.
For a change nobody sees or hears (a refactor, CI, docs), the block holds one line: `none: <why>`.
The show-and-tell check reads the block. After the proof gallery publishes, paste its images below the
block from the proof branch. See .claude/skills/verify/SKILL.md (Show and tell).
-->

```show
<shot>: <caption>
```

## Plan

<!--
The files you expect to touch, and what you claimed on the "In-flight work" issue. Open the PR as a
draft with this section early, so other sessions see an overlap before they write code. The inflight
report prints this section's first lines. See AGENTS.md (Workflow).
-->

## What changed

## Scope

## Tradeoffs

## Blast Radius

## Verification
