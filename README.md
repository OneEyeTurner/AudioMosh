# AudioMosh

Share live audio from your computer with friends while you hang out in Discord. No bot and no server: one friend hosts a room, the others paste a ticket, and audio flows peer to peer over encrypted QUIC.

Planned features:

- Share chosen apps (Spotify, a browser, a game), your whole computer minus Discord, an input device, or local files.
- Center stage: everyone hears one stream, picked openly, by vote, by round robin, or by a shared queue.
- Solo or mix any streams locally, with per-stream volume.
- Send-side effects such as pitch and EQ.

## Download and first launch

Take the file for your OS from the latest release.

- **Linux:** `AudioMosh_<version>_amd64.AppImage`. Run `chmod +x AudioMosh_*.AppImage`, then `./AudioMosh_*.AppImage`. It needs PipeWire and glibc 2.39 or newer (Ubuntu 24.04, Fedora 40, Debian 13 or newer).
- **macOS (Apple Silicon):** `AudioMosh_<version>_aarch64.dmg`. Open it and drag AudioMosh to Applications. The app is signed ad hoc, not notarized, so macOS blocks the first launch: open the app once, then go to System Settings, Privacy & Security and click Open Anyway. If that fails, run `xattr -dr com.apple.quarantine /Applications/AudioMosh.app`. macOS asks once for permission to capture audio. An ad hoc signature changes with every build, so each update asks for Open Anyway and the permissions again. Sharing a single app needs macOS 14.2 or later.
- **Windows:** `AudioMosh_<version>_x64-setup.exe`. Run it. SmartScreen may warn about an unsigned app. Choose More info, then Run anyway.

The repo is private, so friends cannot download from its releases. The owner downloads the files from the draft release and sends them to friends, or adds them as collaborators.

Status: early development. See `ARCHITECTURE.md` for the design and `docs/plan.md` for progress.
