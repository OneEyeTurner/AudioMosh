# Discord Rich Presence

With the setting "Show AudioMosh on my Discord profile" on, a member's Discord profile shows:

- **Moshing with friends**
- Hosting or Listening, and Live or Queue, for example "Hosting · Live (3 of 16)"
- the time since the member joined the room
- the AudioMosh logo
- a **Get AudioMosh** button that opens the latest release. Discord shows buttons to other people only, never on your own profile.

It never shows the room ticket, the room secret, a node id, an invite, names or track titles, and it has no "Ask to join" button. The setting is off until each member turns it on. `ARCHITECTURE.md` (Discord Rich Presence) has the design.

Presence needs a Discord application. Until its id is in the code, builds hide the setting and never talk to Discord.

## Once: create the Discord application

1. Open the Discord Developer Portal at `https://discord.com/developers/applications` and sign in.
2. Click **New Application**, name it `AudioMosh`, accept the terms and click **Create**. Discord shows this name in bold on profiles ("Playing AudioMosh").
3. On **General Information**, optionally set the app icon to `docs/discord-logo.png` and add a short description.
4. Copy the **Application ID**: a number of 17 to 20 digits. It is a public client id, not a secret. Do not copy the Public Key, and never use a Client Secret or Bot token.
5. Open **Rich Presence**, then **Art Assets**. Click **Add Image(s)**, choose `docs/discord-logo.png` (1024 × 1024), and name the asset exactly `logo`. Save changes. A new asset can take a few minutes to show up on profiles.
6. In `app/src-tauri/src/presence/mod.rs`, replace the placeholder in `DISCORD_APP_ID` with the Application ID:

   ```rust
   pub const DISCORD_APP_ID: &str = "123456789012345678";
   ```

7. Merge that through a PR. The next AudioMosh Dev build shows the setting, and the next release does too.

The app needs nothing else: no secret, no OAuth, no redirect URL. Leave **Rich Presence Invite Image** empty, because AudioMosh sends no join secret.

## Check by hand

Do this on each OS with the Discord desktop app running and signed in. A second Discord account, or a friend, sees what others see. The web version of Discord has no local socket, so presence needs the desktop app.

1. Open AudioMosh, then **Settings**, and under **Discord** turn on **Show AudioMosh on my Discord profile**.
2. Host a room. Within a few seconds your profile shows "Moshing with friends", "Hosting · Live (1 of 16)", the logo and a timer counting up from 0:00.
3. Have a friend join. Within about 15 s the count reads 2 of 16, and on the friend's profile (with the setting on) "Listening · Live (2 of 16)".
4. Switch the room to Queue mode. Within about 15 s the state reads "Hosting · Queue".
5. Ask the friend to check that your profile shows the **Get AudioMosh** button and that it opens the latest release.
6. Check that nothing on the profile shows the ticket, a name, a song title or an "Ask to join" button.
7. Turn the setting off. The presence goes within a second or two. Turn it on again, and it comes back.
8. Leave the room. The presence goes.
9. Rejoin, then quit Discord and start it again. The presence comes back within about 30 s of Discord finishing its start.
10. Quit AudioMosh while in a room. The presence goes.
11. With Discord not running at all, host a room. AudioMosh starts and plays as usual.

Linux: test the Discord `.deb` or `.tar.gz`, and the Flatpak (`com.discordapp.Discord`) if you can. A Snap build is looked for too. The Flatpak socket is found only when the Flatpak shares it in `$XDG_RUNTIME_DIR/app/com.discordapp.Discord/`, as it does by default.

## If it does not show

- In Discord, **User Settings**, **Activity Privacy**: "Share my activity" must be on.
- A debug build (`npm --prefix app run tauri dev`) prints `discord presence: ...` lines to the terminal when Discord refuses or drops an update. A release build stays silent.
- Discord takes at most 5 activity updates per 20 s, so AudioMosh sends at most one every 15 s. A change can take that long to show.
