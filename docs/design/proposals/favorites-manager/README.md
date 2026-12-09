# Favorites search and manager

The owner asked for a clear button in the room that opens a clean favorites manager with search. They also asked for a small cover for each favorite, with a neat icon when no art exists, "something not too large for size reasons". This folder held the design for sign-off. The owner signed it off on 2026-12-09 ("favorites looks good") and moved the button to the stage card. The decisions below are final.

Open `index.html` in a browser. The switches on the left change where the button sits, the layout, the icon for a song with no cover, the cover file size, the theme, the motion, the window width, how many favorites there are, and whether you are in a room. Every song, artist and cover is made up. The page makes no outside request.

## Decisions

| Decision | Options in the prototype | Decided | Why |
|---|---|---|---|
| Button | Top bar, queue panel, stage card | The stage card, under the heart. In the lobby, which has no stage card, beside Library | The owner's choice. It sits beside the heart that adds a favorite, so adding and finding favorites live together. This was the one change from the picks, which had the top bar. |
| Layout | Compact, list, grid | List | Two lines show the artist and where the song came from. The 40 px cover reads well from a 64 px file. The grid needs 128 px files for sharp covers, which doubles the size. |
| No cover | Note, vinyl, bars | Note | It reads as music even at 28 px, and it is the app's own `file` icon. The vinyl label shrinks to a dot at 40 px. The bars look like the stage meter, which means "playing now". |
| Cover file | 64 px, 128 px | 64 px JPEG, quality 80, 4 KiB cap | 1.8 KB typical and 3.3 KB at most for 12 test covers. 500 covers take at most 2 MiB. |
| Rows drawn | All, visible | Only the visible rows | 6 ms a keystroke instead of 143 ms with 500 favorites. |

## The button

The button is an icon button on the stage card, under the heart, with the tooltip **All your favorites**. It shows whenever you are in a room, with or without a song on stage. Its icon is three lines and a small heart, so it does not read as the heart itself, which saves the song on stage. The lobby has the same button beside Library.

## The manager

The manager is a modal dialog, like Library. Focus starts in the search field.

- **Search.** Every word you type must appear in the title or the artist. The search ignores case and accents: "senor" finds "Señor", and "coeur" finds "Cœur". It folds text the way `textKey` does, then drops accents with NFKD, and maps ß, æ, œ, ø, ł, đ, ð, þ and ı by hand. Matches are marked in the row, and the search field shows how many match, such as "16 of 499".
- **Sort.** Newest, Title or Artist. Title and Artist sort with `Intl.Collator`, ignoring case and accents, with numbers in order. Songs with no artist sort last under Artist.
- **Rows.** Each row shows the cover, the title, the artist, where the song came from (the link's host, or **Library** when a library file matches), and the day it was saved. Hover or move to a row to see its actions in place of the day.
- **Select and remove.** Click the check box, Ctrl-click, Shift-click, or use the keys below. The bar under the list then offers **Queue**, **Open link**, **Copy** and **Remove** for the selection. Remove asks nothing. A toast offers **Undo** for 10 seconds, and Ctrl+Z works too. Undo restores the songs with their covers, selected.
- **Empty and no match.** With no favorites, the list says how to add one. With no match, it says so and offers **Clear the search**.
- **Narrow window.** The manager fills the window, and a row keeps one action button and Remove. The rest move to the selection bar.

### Keys

| Key | In the list |
|---|---|
| Any letter | Moves to the search field and types it |
| ↓ from the search field | Moves into the list |
| ↑ ↓, Home, End, Page Up, Page Down | Move. ← and → also move in the grid |
| Enter | Queues the song. A song that cannot be queued is copied instead. In the search field, Enter acts on the highlighted song, which is the first match after you type |
| Space | Selects or clears the song |
| Shift+↑ ↓ | Extends the selection |
| Ctrl+A | Selects every song shown |
| Ctrl+C | Copies "title by artist" for the selection, or the current song |
| Delete, Backspace | Removes the selection, or the current song |
| Ctrl+Z | Undoes the last removal |
| Esc | Clears the selection, then the search, then closes the manager |

The list is a `listbox` with `aria-multiselectable`. The row buttons are for the pointer and are hidden from screen readers. The keys and the selection bar do the same things, so no control hides inside an option.

### Actions that already exist

The manager only offers actions the app already has. Each one runs in Rust by the favorite's key, so the link never reaches the webview.

- **Queue** works for a favorite with a link, through the path `enqueue_url` uses. It also works for one that matches a library file, through `library_queue`. A friend's live share has neither, so its main action is **Copy**. In the lobby nothing can be queued.
- **Open link** opens the favorite's own link with the opener plugin, as `links::open_page` does for its two pages. The link is one this user queued. The webview still gets no opener permission.
- **Copy** writes "title by artist", one song a line, with the clipboard plugin, as invites do. The webview still gets no clipboard permission.

### Only the visible rows are drawn

Drawing 500 rows on every keystroke is too slow. In this container's headless Chromium, filtering and drawing took 143 ms a keystroke with every row drawn, and 6 ms with only the visible rows drawn (11 ms in the grid). Each figure is the median of 5 runs through 11 queries. A frame with nothing to do took 33 ms there, so the figures leave that frame out. The prototype rebuilds rows with `innerHTML`, which is not how Svelte draws. Still, the cost grows with the number of rows on the page. Rows have one height, so the build can draw only the rows in view, plus 6 on each side, and keep spacers for the scrollbar. Set **Rows drawn** to **All** in the prototype to compare.

## Covers

### What is kept

| Cover | Room art | 64 px q80 | 64 px q70 | 48 px q80 | 96 px q80 | 128 px q80 | 64 px WebP lossless |
|---|---|---|---|---|---|---|---|
| Photo, stage | 4684 | 2284 | 1914 | 1629 | 3819 | 5351 | 7798 |
| Illustration | 9612 | 3189 | 2605 | 2231 | 5578 | 8925 | 9930 |
| Logo on white | 4249 | 1905 | 1689 | 1471 | 2922 | 4005 | 2670 |
| Texture | 1184 | 843 | 805 | 763 | 1053 | 1325 | 1864 |
| Gradient | 2084 | 1079 | 982 | 894 | 1452 | 1985 | 3148 |
| Film grain | 3286 | 1183 | 1023 | 932 | 1863 | 3157 | 4006 |
| Flat shapes and type | 5046 | 2203 | 1888 | 1653 | 3255 | 4738 | 5022 |
| Dark glow | 1769 | 996 | 920 | 859 | 1277 | 1678 | 2940 |
| Op-art rings | 8634 | 1726 | 1473 | 890 | 4676 | 7946 | 3788 |
| Collage | 9474 | 3331 | 2770 | 2345 | 5718 | 8760 | 9926 |
| Photo, two people | 4862 | 2289 | 1949 | 1649 | 3867 | 5468 | 7944 |
| Clouds | 1408 | 803 | 764 | 720 | 1024 | 1418 | 2016 |
| **Median** | **4466** | **1816** | **1581** | **1202** | **3088** | **4372** | **3897** |
| **Largest** | **9612** | **3331** | **2770** | **2345** | **5718** | **8925** | **9930** |

Sizes are in bytes. Each cover went through the room's real pipeline with the `image` crate the app builds: the sharer's `art::encode`, the receiver's `art::reencode`, then a square crop scaled with Lanczos3 and saved as a JPEG. `thumbs/` holds the tool, the script that makes the covers, and `sizes.tsv`.

- A 64 px JPEG at quality 80 is 1.8 KB for the median cover and 3.3 KB for the largest. On a 2x screen it fills a 32 px cover exactly and a 40 px cover from 1.25x.
- WebP is not worth it. The `image` crate writes only lossless WebP, which is twice the size of the JPEG. Lossy WebP needs libwebp, a C library the app does not have.
- The cap is 4 KiB a file. A cover over 4 KiB at quality 80 is saved again at 70, 60, then 50, and is not kept if it still does not fit. No test cover needed a second try.
- The budget is at most 500 files of 4 KiB, so 2 MiB. At the median, 500 covers take 0.9 MB.
- The grid would need 128 px files: 4.4 KB typical, 8.9 KB largest, so a 10 KiB cap and a 5 MiB budget.

### Where covers come from

Only a live share that shows its song has art. The room carries a queued track's title alone, so a queued track gets the icon.

`add_favorite` takes the art from Rust's own copy of the song on stage, the `Playing` that the host sent and `playing::check` passed. It never takes image bytes from the webview. Rust decodes the art as a JPEG of at most 128 × 128 pixels with the limits `art.rs` already uses, scales it to 64 px, and encodes it again. A peer's bytes never reach the disk.

### Where covers are kept

- Covers go in a folder beside `favorites.json`: `favorite-covers/`, or `<MOSH_IDENTITY>.favorite-covers/` with the override.
- Each file is named by the favorite's key: the FNV-1a 64 hash that `link_id` uses, as 16 hex digits, then `.jpg`. No name or path from a peer is used.
- A file is written through a temporary file and a rename, as `favorites.json` is.
- Removing a favorite deletes its cover. Rust keeps the removed favorites and their cover bytes in memory, so Undo can write them back. It drops them at the next removal or when the manager closes.
- On load, Rust deletes every file in the folder that is not the cover of a favorite, is over 4 KiB, or is not a JPEG of 64 × 64 by `jpeg_size`. It deletes links and folders it finds there without following them.

### Older files

`favorites.json` does not change. 0.4.0 reads a newer file unchanged and never looks in the folder. A favorite removed in 0.4.0 leaves its cover behind, and the next newer build deletes it on load. A favorite saved before this change has no cover and shows the icon.

### How the webview gets covers

The webview gets covers as `data:` URLs, which the CSP already allows for art. The manager asks for every cover once when it opens, with `favorite_covers()`, and keeps them by key while the app runs. A cover never changes for a key. `favorites()` stays as small as it is now. At the median, the one call carries 1.2 MB of base64. At the cap, it carries 2.7 MB.

### The icon for a song with no cover

The icon takes its hue from the favorite's key, from a list of 14 hues that read well in both themes. The same song keeps the same color everywhere. The tile is a soft gradient of that hue, and the glyph is a lighter or darker shade of it, depending on the theme.

## The build

The build follows in the same PR once the owner signs off. It is expected to touch these files:

- `crates/mosh-engine/src/playing/art.rs`: a thumbnail function that uses the same decode limits.
- `app/src-tauri/src/favorites.rs`: covers, the undo stash, the orphan sweep, and the `favorite_covers`, `queue_favorite`, `open_favorite_link`, `copy_favorites` and `undo_remove_favorites` commands, with Rust tests for saving, the caps, the sweep, and missing art.
- `app/src/lib/favorites.ts`, `favorites.test.ts` and `favorites.cases.json`: search folding, matching, marks and sort, with cases.
- New `FavoritesPanel.svelte` and `FavoritesButton.svelte`. Changes to `Header.svelte`, `Lobby.svelte`, `App.svelte`, `store.svelte.ts`, `api.ts`, `Icon.svelte` and `FavoritesSettings.svelte`.
- `.claude/skills/verify/`: a journey that favorites a song with art, opens the manager, searches, removes and undoes.
- `ARCHITECTURE.md`: Favorites and Persisted files, with the limits above.

The prototype is deleted once the build is done.

## Answers to the open questions

The owner kept every pick but the button's place.

1. **Where does the button go?** The stage card, under the heart. The lobby has it beside Library.
2. **Which layout?** The list.
3. **Which icon for a song with no cover?** The note.
4. **What does Settings > Favorites show?** The count and an **Open Favorites** button, in place of its own list, so the manager is the only place to manage favorites.
5. **What does Enter do for a song that cannot be queued?** It copies "title by artist".
6. **How far back does Undo go?** The last removal only, with a 10-second toast and Ctrl+Z while the manager is open.
7. **Should Open link stay?** Yes. Rust opens only the user's own saved link, by key, and the webview gets no opener permission.
8. **How do covers reach the webview?** In one call when the manager opens.
9. **Does the manager remember the sort?** Yes, until the app closes. It is not saved in `settings.json`.

## Rerun the evidence

Each command runs from the repository root.

```bash
node docs/design/proposals/favorites-manager/shots.cjs
```

```bash
node docs/design/proposals/favorites-manager/check.cjs
```

```bash
python3 docs/design/proposals/favorites-manager/thumbs/covers.py /tmp/covers
```

```bash
cargo run --release --manifest-path docs/design/proposals/favorites-manager/thumbs/Cargo.toml --target-dir /tmp/thumbs-target -- /tmp/thumbs /tmp/covers/*.png
```

`shots.cjs` needs Playwright's Chromium and ffmpeg with libwebp. `check.cjs` drives the manager by keyboard and checks 26 behaviors. `covers.py` needs Pillow. Four of its covers crop pictures that ship with Go and LibreOffice on Linux, and it skips them where those files are missing.
