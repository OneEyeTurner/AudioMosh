# layout

The room page as a member looks at it. The app hosts as ada and shares a tone. Three `mosh` guests join, dj's queued beat takes the stage, and cy is at work in Library (`--menu library`). The page's script, `layout.js`, measures each step and reports a line that ends `ok=true` or `ok=false`. A step that throws reports `PARTFAIL` and the script goes on, so every shot is taken.

| Step | Line | What passes |
|---|---|---|
| The two bars | `BARS top`, `BARS chat` | The eight controls of the top bar and the six of the chat bar have one height and one center line, before the share (`idle`) and with it (`sharing`). In a 640 px window, where a bar wraps, one height |
| The stage card's column | `COLUMN kind=live`, `COLUMN kind=queue` | Under each of the 11 looks, on a live share and on a queued track: the state, the look picker, the favorites and the heart share a right edge, and the buttons share a center line, a size and a gap |
| The look picker's place | `PLACES` | The picker is at one place from the card's top right corner in all 22 measurements |
| The stage visuals | `VISUAL where=wide`, `VISUAL where=narrow` | The back canvas reaches at least 8 px past the card, the card clips nothing, the canvas fades out before each edge where the ground goes on (`edge`), nothing lies under the card's text (`text`) or under the stage bar's line (`below`), and the Moons and the River draw past the card's box (`past`) |
| The saucers' layer | `SKY`, `WORKER` | With one saucer at a time made to take the pointer, a click at its middle still reaches the page, for every saucer in the window. The layer takes no pointer events. The same holds for cy's alien, which hovers by the Library button |
| The chat window | `CHAT_ALL`, `CHAT_HAND` | With the switch off the window lists typed words, a reaction and an alien's own line. With it on it lists no line of an alien's own, the switch reads `aria-checked="true"`, it took the keyboard focus, and `chatHandOnly` is saved |
| The alien settings | `SETTINGS`, `PARK` | Settings, Appearance shows "Park the aliens" off and "Keep aliens off the controls" on. With Park on no saucer drifts more than 16 px in 4 s of the beat, less than it flew before, and the sky is not still: Motion is as it was |

It leaves `layout-app.log`, `layout-app.err`, `layout-app.wav` (what the app played, which no check reads), the guests' `layout-<name>.err`, `layout-beat.wav` and the shots that `gallery` lists, plus `layout-room.png` and `layout-wide-river.png`.
