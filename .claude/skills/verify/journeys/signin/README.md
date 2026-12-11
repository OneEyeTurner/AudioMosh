# signin

A YouTube video that asks for a sign-in, with **Use my browser's YouTube sign-in** off, then on. The app hosts as ada and turns on YouTube links from `tools_fixture`, the folder that stands in for the yt-dlp and Deno releases. The page's script, `signin.js`, pastes the link of one video three times. No browser, no cookie and no account is read, and nothing reaches YouTube: the fake yt-dlp (`signin_ytdlp` in `run.sh`) answers by its arguments alone, and keeps each run's arguments in `signin-run-<n>.args`.

| Run | The fake yt-dlp gets | It answers |
|---|---|---|
| any first run | no `--cookies-from-browser` | yt-dlp's own line for an age-restricted video: `ERROR: [youtube] AudioMosh18: Sign in to confirm your age. … Use --cookies-from-browser or --cookies for the authentication. …` |
| a second run | `--cookies-from-browser chrome` | `ERROR: could not find chrome cookies database in "/home/ada/.config/google-chrome"`, as yt-dlp says it, path and all |
| a second run | `--cookies-from-browser firefox` | a 3 s WAV, titled "Night Shift (Uncut)" |

| Step | Line | What passes |
|---|---|---|
| The switch off, as a new install has it | `OFF` | The link box says "YouTube asks for a sign-in for this video. Turn on Use my browser's YouTube sign-in in Settings, Library, YouTube links." Nothing queues, and the text holds no `--cookies` and no link |
| Settings, Library, YouTube links | `SETTING`, `ON` | The checkbox is named "Use my browser's YouTube sign-in" and starts unticked, with no browser list. Ticked, it is saved, and a `<select>` lists the eight browsers yt-dlp reads on Linux, Firefox first and picked. It is never a text field |
| Chrome picked | `UNREAD` | The link box says yt-dlp could not read Chrome's cookies and suggests Firefox. The text holds no path, no `ada` and none of yt-dlp's words |
| Firefox picked | `PICKED`, `SIGNED_IN` | The pick is saved, and the song downloads and queues under its title |
| yt-dlp's runs | `signin-run-<n>.args` | Five runs: one with the switch off, then two for each browser. Runs 1, 2 and 4 carry no cookies argument. Run 3 carries `--cookies-from-browser chrome` once, run 5 `--cookies-from-browser firefox` once |
| What is kept | `settings.json` | `youtubeSignIn` is true and `youtubeBrowser` is `firefox` |
| What the app prints | `signin-app.log`, `signin-app.err` | Neither holds `--cookies`, `cookies database` or the path |

The real cookie read is not covered: that needs a real browser profile and a real account, which no test here may use.

It leaves `signin-app.log`, `signin-app.err`, `signin-song.wav`, `signin-ytdlp.sh`, `signin-run-1.args` to `signin-run-5.args`, the folder `signin-tools`, and the shots that `gallery` lists.
