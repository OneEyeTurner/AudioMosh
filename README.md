# AudioMosh

Share live audio from your computer with friends while you hang out in Discord. No bot, and no server carries your audio: one friend hosts a room, the others paste a ticket, and audio flows peer to peer over encrypted QUIC. If you sign in with Discord, AudioMosh's sign-in service keeps your device's key for about a week so your friends can find you, and you can turn that off.

What it does:

- Share chosen apps (Spotify, a browser, a game), your whole computer, an input device, or local files. Sharing your whole computer leaves out AudioMosh and Discord on Linux and macOS. On Windows it leaves out only AudioMosh, so it shares Discord too, and the share sheet warns you.
- Center stage: everyone hears the stage, picked openly, by vote, by round robin turns that follow the song, or by a shared queue, or up to four streams at once in Multi.
- A volume for each stream you hear, and in Multi a level for each seat and your own level for the whole stage. The `mosh` command-line tool can still solo or mix any streams, for testing.
- Effects on queued tracks: speed, pitch, bass boost and reverb.

## Download and first launch

Take the file for your OS from the latest release.

- **Linux:** `AudioMosh_<version>_amd64.AppImage`. Run `chmod +x AudioMosh_*.AppImage`, then `./AudioMosh_*.AppImage`. It needs PipeWire and glibc 2.39 or newer (Ubuntu 24.04, Fedora 40, Debian 13 or newer).
- **macOS (Apple Silicon):** `AudioMosh_<version>_aarch64.dmg`. Open it and drag AudioMosh to Applications. The app is signed ad hoc, not notarized, so macOS blocks the first launch: open the app once, then go to System Settings, Privacy & Security and click Open Anyway. If that fails, run `xattr -dr com.apple.quarantine /Applications/AudioMosh.app`. macOS asks once for permission to capture audio. An ad hoc signature changes with every build, so a version you download by hand asks for Open Anyway and the permissions again. Sharing a single app needs macOS 14.2 or later.
- **Windows:** `AudioMosh_<version>_x64-setup.exe`. Run it. SmartScreen may warn about an unsigned app. Choose More info, then Run anyway.

## Updates

Install once by hand, then AudioMosh updates itself. It checks this repo's Releases shortly after it starts and every 6 hours. When a new version is out, a banner says "AudioMosh <version> is ready". Choose **Restart to update**, or **Later** to keep going. In a room the button reads **Leave room and restart**, because the app restarts. It never restarts on its own. To look now instead of waiting, open Settings with the gear and choose **Check for updates**. Every update is checked against the project's signing key before it installs.

- v0.1.0 has no updater, so install the next release by hand once. Updates arrive in the app after that.
- **Linux:** only the AppImage updates itself. Keep it in a folder you can write to, such as `~/Applications`.
- **Windows:** the installer shows a short progress window and starts AudioMosh again.
- **macOS:** the app replaces itself in Applications. Run it from Applications, not from the mounted dmg. macOS may ask for the audio capture permission again after an update.

Testers can follow `main`: tick **Get dev builds (from main)** in Settings, About, Updates. Dev builds may not join rooms of friends on stable. Untick it to go back to the newest release. **AudioMosh Dev**, the separate app testers used before, no longer updates; if you have it, install AudioMosh and tick the box. Its settings and identity key don't carry over.

A tagged build lands in a draft release. Once the owner publishes it, installed apps offer the update and new friends download the file for their OS from the Releases page. The steps are in `docs/releasing.md`.

## YouTube and other links

Paste a link into a room's queue to play it at your turn. Only your computer downloads it. Direct links to MP3, M4A, FLAC, Ogg Vorbis and WAV files work as they are. YouTube and most other sites need yt-dlp, and YouTube also needs Deno. The queue offers **Enable YouTube links**: one click downloads both from their official GitHub releases into AudioMosh's own folder, checks them against the checksums published with each release, and yt-dlp's checksums against its signing key, before anything runs. Downloading from YouTube may break YouTube's terms, and you are responsible for what you play. While you use links, AudioMosh looks for a new yt-dlp once a day and a new Deno once a week. Settings, under YouTube links, shows the versions and has **Update now** and **Remove**. A yt-dlp you installed yourself always wins, and **Install it yourself** under the button lists the commands for your OS.

Open Settings with the gear to set the name the lobby offers, your output device, the volume streams start at, the mode for rooms you host, and the theme, accent color, motion and text size. Settings live in one file in the app's config folder, which dev builds share.

## Storybook

Storybook shows the app's screens and components in a browser, with no Rust build and no real room.

```bash
npm --prefix app install
npm --prefix app run storybook          # http://localhost:6006
npm --prefix app run build-storybook    # static site in app/storybook-static
```

Stories live in `app/stories/`, never under `app/src`, which ships in the app. The toolbar switches theme and accent.

- **Screens** (`stories/screens/`) mount the real `App.svelte`. Each story is a `World` (`stories/fixtures/world.ts`): what Rust would answer. `stories/fixtures/room.ts` builds rooms. A `play` function clicks to where the story starts.
- **A new component** gets `stories/components/<name>.stories.ts`. Copy `kind-chip.stories.ts`. A component that takes snippets or needs a parent to sit in gets a small Svelte file in `stories/components/frames/`.
- **The Tauri mock** (`stories/tauri/`) stands in for every `@tauri-apps` module. `backend.ts` has one handler per command the app invokes. The Actions panel shows each call. A command with no handler rejects and warns, so add a handler when you add a command. `emit(event, payload)` sends what Rust would.

A screen reloads the frame when it follows another screen, because the app's stores keep their state for the life of the page.

`node app/stories/smoke.mjs` opens every story of a built Storybook in Chromium, fails on any error or missing handler, and saves a picture of each. It needs a Playwright installed on your machine; the app does not depend on one. CI builds Storybook and does not run this.

The `chromatic` workflow publishes Storybook to Chromatic, where each story can be commented on and each changed story's picture is compared with the last accepted one. Pictures are metered by the month, so it runs only on a PR that changes `app/`, only once the PR is ready for review, and only for the stories the change reaches. It needs the `CHROMATIC_PROJECT_TOKEN` repository secret and does nothing without it. A changed picture never fails the check: accept or reject it on Chromatic.

Status: early development. See `ARCHITECTURE.md` for the design and `docs/plan.md` for progress.
