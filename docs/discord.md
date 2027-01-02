# Discord Rich Presence

With the setting "Show my room on my Discord profile" on, a member's Discord profile shows:

- **Moshing with friends**
- Hosting or Listening, and Live or Queue, for example "Hosting · Live (3 of 16)"
- the time since the member joined the room
- the AudioMosh logo
- a **Get AudioMosh** button that opens `https://audiomosh.party/join/`, the page with the downloads. Discord shows buttons to other people only, never on your own profile.

It never shows the room ticket, the room secret, an address, names or track titles. The setting is off until each member turns it on. A host can also have **Put a Join button on my profile** (below), which swaps the button for Discord's own join button. It starts ticked for a member who is signed in with Discord. Discord words that button, and may show it as **Ask to Join**. `ARCHITECTURE.md` (Discord Rich Presence) has the design.

Presence needs a Discord application. Its id, `1579251998383939636`, is `DISCORD_APP_ID` in `app/src-tauri/src/presence/mod.rs`, so every build shows the setting. A build whose id is not a Discord id hides the setting and never talks to Discord.

## Once: create the Discord application

The owner did this once, for the id above. The steps stay for a new application.

1. Open the Discord Developer Portal at `https://discord.com/developers/applications` and sign in.
2. Click **New Application**, name it `AudioMosh`, accept the terms and click **Create**. Discord shows this name in bold on profiles ("Playing AudioMosh").
3. On **General Information**, optionally set the app icon to `docs/discord-logo.png` and add a short description.
4. Copy the **Application ID**: a number of 17 to 20 digits. It is a public client id, not a secret. Do not copy the Public Key, and never use a Client Secret or Bot token.
5. Open **Rich Presence**, then **Art Assets**. Click **Add Image(s)**, choose `docs/discord-logo.png` (1024 × 1024), and name the asset exactly `logo`. Save changes. A new asset can take a few minutes to show up on profiles.
6. In `app/src-tauri/src/presence/mod.rs`, replace the placeholder in `DISCORD_APP_ID` with the Application ID:

   ```rust
   pub const DISCORD_APP_ID: &str = "123456789012345678";
   ```

7. Merge that through a PR. The next release shows the setting, and so do dev builds of `main` (Get dev builds in Settings, About, Updates).

Presence needs nothing else: no secret, no OAuth and no redirect URL. [Sign in with Discord](#sign-in-with-discord) does need OAuth2 settings on the same application, and still no secret. **Rich Presence Invite Image** is optional: Discord shows it when someone sends an invite to join in a chat. `docs/discord-logo.png` works there too.

## Check by hand

Do this on each OS with the Discord desktop app running and signed in. A second Discord account, or a friend, sees what others see. The web version of Discord has no local socket, so presence needs the desktop app.

1. Open AudioMosh, then **Settings**, and under **Discord** turn on **Show my room on my Discord profile**.
2. Host a room. Within a few seconds your profile shows "Moshing with friends", "Hosting · Live (1 of 16)", the logo and a timer counting up from 0:00.
3. Have a friend join. Within about 15 s the count reads 2 of 16, and on the friend's profile (with the setting on) "Listening · Live (2 of 16)".
4. Switch the room to Queue mode. Within about 15 s the state reads "Hosting · Queue".
5. Ask the friend to check that your profile shows the **Get AudioMosh** button and that it opens `https://audiomosh.party/join/`. Signed in with Discord, first untick **Put a Join button on my profile**.
6. Check that nothing on the profile shows the ticket, a name or a song title, and, with the next setting off, no **Ask to Join** button.
7. Turn the setting off. The presence goes within a second or two. Turn it on again, and it comes back.
8. Leave the room. The presence goes.
9. Rejoin, then quit Discord and start it again. The presence comes back within about 30 s of Discord finishing its start.
10. Quit AudioMosh while in a room. The presence goes.
11. With Discord not running at all, host a room. AudioMosh starts and plays as usual.

Linux: test the Discord `.deb` or `.tar.gz`, and the Flatpak (`com.discordapp.Discord`) if you can. A Snap build is looked for too. The Flatpak socket is found only when the Flatpak shares it in `$XDG_RUNTIME_DIR/app/com.discordapp.Discord/`, as it does by default.

## Put a Join button on my profile

Before friends could walk in, this setting was **Let Discord friends ask to join**, and everyone who used it knocked. Now a Discord friend of a signed-in host who presses it walks in, unless the host turns off **Friends can walk in**: the join code is the same always-ask invite, and the friend's pass is what skips the knock (`docs/design/invites.md`, decision 9). Everyone else knocks, as described below.

Only while **Show my room on my Discord profile** is on. While the member hosts, the button is its own, as this section says. While it is a guest, its profile shows the host's button when the host shares it, and **Get AudioMosh** when not ([Members show it too](#members-show-it-too)). Until you tick or untick it, it is ticked while you are signed in with Discord and unticked while you are not. Your own tick or untick stays. Turning presence off forgets a tick, so a signed-out host has to tick it again, and it keeps an untick. A settings file from an older build counts a ticked box as your choice and an unticked box as never touched. While the member hosts, the app makes an invite labelled `Discord` that always asks first, and puts its **join code** on the profile as Discord's join secret. Discord then shows **Ask to Join** instead of **Get AudioMosh**.

1. A friend clicks **Ask to Join** on the host's profile. Discord asks the host's AudioMosh, which says yes at once: the real gate is the knock.
2. The friend clicks **Join** in Discord. Discord opens their AudioMosh through `discord-1579251998383939636://`, and hands it the join code over its local socket.
3. The friend's join form fills, as with a link, with the host device's fingerprint, and joins only on their click.
4. The friend knocks. The host sees a card that says the knock came through `Discord`, and picks **Admit** or **Deny**.

What Discord gets: the join code alone, which is a `mosh2` ticket with the host's id and the invite's token and no IP address or relay (at most 128 characters, Discord's limit). The friend's app finds the host by its id through iroh's address lookup, which returns the host's relay and may return its addresses. The code is no room secret: every friend who uses it knocks, even from a device the host let in before in another room. Only someone already admitted in this room gets back in on their key. Discord may offer Ask to Join to anyone who can see your activity, such as people in a server you share, not only friends; each of them knocks too. It admits new people for 15 minutes, and a fresh one replaces it every 10. Once the host's gate lists the fresh one, the old one expires at once, so only one code lets anyone new in. A friend the old code let in still gets back in on their key, and a knock still waiting on it still waits for the host. If the fresh code comes inside the 15 s rate limit, or Discord refuses it, the app hangs up rather than leave the old code on the profile. After a refusal the profile shows **Get AudioMosh** until Discord takes a fresh code, and Settings says so under the box. Every knock through Discord counts against one link's share of the room's waiting list, 4 of its 12 places. Friends who ask from their lobby hold 4 at most, so the host's own links always have 4 between them, however many people ask through Discord. Turning the setting off, turning presence off, the room ending or this member no longer hosting takes the code off the profile at once and turns every Discord invite off, and the knocks waiting on any of them go too. If the 15 s rate limit blocks the update, the app hangs up instead, which makes Discord clear the profile, and shows the room again once the gap has passed. **Turn off all links** turns the Discord invite off too, and the app makes no new one until the setting goes off and on. The invite panel never lists the Discord invite, refuses the label `Discord` for other links, and refuses to copy it or to make it skip approval.

**What the join code gives away.** The join code carries the host's device id: the public key of the long-lived `identity.key` in the app config folder, which is the same in every room this computer hosts. The app's endpoint uses that key whenever it is in a room, as host or as guest, and publishes it to iroh's address lookup. So anyone who asks to join, admitted or denied, keeps a stable handle on the host's computer across rooms: they can recognize the same host in a later room, and whenever that computer is in any room they can look it up by that id, find its relay server, and may learn its public IP address from the lookup or from a direct connection. Keep the setting on only for an audience you accept that from, such as people who could see your activity anyway. A signed-in host has it on without ticking it. The setting's help text says this too. Per-room keys would end it, and are left for later.

**What the button cannot do.** Discord's own **Join** does nothing visible on a computer without AudioMosh. Discord does not document a custom button beside a join secret, so the app cannot show **Get AudioMosh** next to **Join**. The page at `https://audiomosh.party/join/` says what to do when **Join** did nothing, for someone who finds it.

**What the local socket can do.** From Discord's own client library (`discord-rpc`), whose protocol the app speaks: `SET_ACTIVITY` takes `secrets.join` (at most 128 bytes) beside a `party` with an id and a size; `SUBSCRIBE` to `ACTIVITY_JOIN` brings the join secret when the user clicks Join on a friend's profile or invite, and to `ACTIVITY_JOIN_REQUEST` brings the user id of a friend who asks; `SEND_ACTIVITY_JOIN_INVITE` and `CLOSE_ACTIVITY_JOIN_REQUEST` answer a request. Discord opens an app that is not running through the scheme `discord-<application id>://`, and hands the secret over only once the app connects and subscribes, so the app waits 60 s for it. No Social SDK is needed for this: the hand test below (Test Ask to Join by hand) passed on 2026-12-08 with AudioMosh 0.3.0, so Discord still honours join secrets from the local socket. If a later Discord client stops showing **Ask to Join**, the Social SDK is the next step. Not documented: whether Discord shows custom buttons beside a join secret, so the app sends no button while it offers a code.

**The scheme.** The app registers `discord-1579251998383939636`, and on Linux the copy installed or started last owns it, as on Windows and macOS. Since P33 (#98) there is one app, with dev builds as a setting, so no second app competes for the scheme. A link with that scheme carries nothing, so anyone who opens one only makes the app ask Discord for a join code for a minute.

### Members show it too

A member's profile can show the host's Join, so a friend who sees them in a room can join it. Two people decide, each for their own profile:

- **The host**, with **Members can put Join on their profiles too**. It is ticked unless you untick it, and it applies only while you are signed in with Discord and **Put a Join button on my profile** is on. Otherwise the box is disabled and its help text says what to turn on.
- **The member**, with its own **Show my room on my Discord profile** and **Put a Join button on my profile**.

The host's app sends its members the join code it offers and nothing else, over the room's own encrypted connection. The browser listener and builds before room version `audiomosh/35` are not sent it. A member's app drops a code that names any computer but the one it is connected to, so a host cannot make its members advertise someone else's. The design is decision 10 in `docs/design/invites.md`.

**Who gets in.** Whoever presses Join on a member's profile dials the host and uses the host's always-ask Discord invite. A Discord friend of the host walks in while **Friends can walk in** is on. Everyone else knocks at the host, a member's own friends included, and the card says `Discord` whichever profile they pressed. All Discord knocks still share 4 of the 12 waiting places. More profiles mean more strangers can fill those 4, so untick the box when that happens.

**What it gives away.** The host's device id, as above, now to the Discord friends of each member and the people in servers they share. The host may not know them, and it cannot be taken back: unticking the box stops new people, not the ones who already pressed Join. The member's profile tells whoever presses Join which host the member is with.

**Taking it back.** Unticking the members' box, and kicking a member while the box is ticked, each replace the code at once, because members hold the old one. The app makes a fresh code for the host's own profile, sends it to the members that remain when the box is ticked, and expires the old one. Knocks already waiting stay, and so do the people already let in. The host's profile and the members' can go blank for up to 15 s while the code changes. **Turn off all links** ends the code on every profile. A member that leaves by itself changes nothing. A kicked person who can see a member's profile can still press Join there and knock from a new device, and the host sees that knock without a "was kicked" mark. Untick the box to stop that.

### Test Ask to Join by hand

You need two Discord accounts that are friends, on two computers (or one computer and a friend). Use dev builds of `main` on both: AudioMosh with Get dev builds (from main) ticked in Settings, About, Updates.

1. On the host, turn on **Show my room on my Discord profile** and **Put a Join button on my profile**, then host a room.
2. On the friend's Discord, open the host's profile. It shows **Ask to Join**, not **Get AudioMosh**. If it shows the button, Discord ignores the join secret: stop and report it.
3. Click **Ask to Join**. With AudioMosh closed on the friend's computer, Discord shows **Join** after a moment; click it. AudioMosh opens, and the lobby shows "Invite link opened" with a host device fingerprint. Check it against the host's.
4. Click **Join this room**. The host sees a knock card through `Discord`. Click **Admit**. The friend is in.
5. Repeat with AudioMosh already open on the friend's computer. The form fills in the open window.
6. On the host, turn **Put a Join button on my profile** off. Within a second or two the friend sees **Get AudioMosh** again (or no activity for up to 15 s). A Join clicked from an older Discord message now fails with a turned-off invite.
   Turn **Show my room on my Discord profile** off and on again: **Put a Join button on my profile** stays unticked, and the profile shows **Get AudioMosh** until you tick it.
7. Turn it on, then click **Turn off all links** in the invite panel. The profile drops **Ask to Join**. It comes back only after the setting goes off and on.
8. Leave the room. The profile clears.

### Test Join by default by hand

You need two Discord accounts that are friends, both in the **desktop** Discord client. Web Discord has no local socket. "A fresh settings file" means AudioMosh has never saved `settings.json` there: move the file aside first.

1. On the host, sign in with Discord in AudioMosh, turn on **Show my room on my Discord profile**, and do not touch **Put a Join button on my profile**. The box is ticked. Host a room. The friend sees **Join** or **Ask to Join** on the host's profile.
2. Untick the box. The friend sees **Get AudioMosh**. It opens `https://audiomosh.party/join/`, which shows the **Get AudioMosh** page with the downloads.
3. Restart AudioMosh and host again. The box is still unticked.
4. Quit AudioMosh, move `settings.json` aside and start it signed out. Turn presence on and host. The box is unticked, and the friend sees **Get AudioMosh**. Sign in: without a save, the box is ticked and the friend sees **Join**. Sign out: the friend sees **Get AudioMosh** again.
5. In a build from before this change, tick the box, then update. The box is still ticked, signed in or out, and the friend sees **Join**.

### Test Join on a member's profile by hand

You need three Discord accounts in the **desktop** client and three computers: a host, a member and a visitor who is a Discord friend of the member and not of the host. With two computers, run the host and the member on them and look at the member's profile from a third account on a phone. The phone shows whether the button is there and cannot press it. Use dev builds of `main` on each.

1. On the host, sign in with Discord in AudioMosh, turn on **Show my room on my Discord profile**, and leave both Join boxes ticked. Host a room, and let the member in through a link.
2. On the member, turn on **Show my room on my Discord profile** and **Put a Join button on my profile**. Within about 15 s the visitor sees **Join** or **Ask to Join** on the member's profile.
3. As the visitor, press it and join. The lobby shows the host's device fingerprint, not the member's. The host sees a knock card through `Discord`. Click **Admit**. The visitor is in.
4. Have the visitor leave. On the host, untick **Members can put Join on their profiles too**. Within about 15 s the member's profile shows **Get AudioMosh**, and the host's own still shows **Join**. A Join the visitor's Discord still offers from before now fails with an expired invite.
5. Tick the box again. The member's profile shows **Join** within about 15 s.
6. Let one more member in and kick it. The host's profile and the remaining member's show **Join** again within about 15 s. A Join offered from before the kick fails.
7. On the member, untick **Put a Join button on my profile**. Its profile shows **Get AudioMosh**, and the host's does not change. Tick it again.
8. Hand the room to the member (**Make host now**), with the member signed in with Discord. Both profiles show **Join** within about 15 s, and it now leads to the new host's fingerprint.
9. Join with a member on a build from before this change. Its profile shows **Get AudioMosh**, and nothing else about the room changes for it. If you have no third computer, join from the invite page in a browser too: that listener plays as before.

## If it does not show

- In Discord, **User Settings**, **Activity Privacy**: "Share my activity" must be on.
- A debug build (`npm --prefix app run tauri dev`) prints `discord presence: ...` lines to the terminal when Discord refuses or drops an update. A release build stays silent.
- Discord takes at most 5 activity updates per 20 s, so AudioMosh sends at most one every 15 s. A change can take that long to show.

A host with **Show my room on my Discord profile** and **Put a Join button on my profile** both ticked can still show **Get AudioMosh** instead of the Join button:

- **The first 15 s of a room.** The profile can show the room before its first join code is made. The code then waits for the next update.
- **Discord refused the join code.** Settings, **Discord** says so under **Put a Join button on my profile**. AudioMosh tries each code once, and makes a fresh one every 10 minutes. To try at once, untick the box and tick it again.
- **The host turned off all links.** That turns the Discord invite off too, and AudioMosh makes no new one in that room until **Put a Join button on my profile** is unticked and ticked again. The members' box does not restart it.
- **Four live Discord invites.** A room holds at most 4 at a time. AudioMosh asks again every 30 s, and gets a code once one of them expires or is turned off.

A guest's profile shows **Get AudioMosh** instead of the host's Join button when any of these holds:

- **The guest's own boxes.** **Show my room on my Discord profile** and **Put a Join button on my profile** must both be on for the guest too.
- **The host does not share it.** The host must be signed in with Discord, with **Put a Join button on my profile** and **Members can put Join on their profiles too** ticked.
- **An older build.** The host and the guest both need a build with this change.
- **The guest lost its connection to the host.** The button goes once the guest notices, about 10 s after a host vanishes, and comes back once the guest is back in the room.
- **The host has no code to share**, for one of the reasons above: it turned off all links, or it has four live Discord invites.
- **Discord refused the join code** on the guest's side. The guest's Settings says so, as a host's does.

## Sign in with Discord

A member can sign in with their Discord account in **Settings**, under **Discord**, **Account**. It is separate from the profile settings above, and each works without the other. Signing in does not change who gets into a room.

### What you see

- Signed out: a **Sign in with Discord** button, and what signing in shares.
- After the click, your browser opens Discord, which asks you first. AudioMosh says **Waiting for Discord in your browser…** and offers **Cancel**.
- Signed in: your Discord picture, name and username, the number of friends on Discord, **Sign out**, and **List this device for Discord friends** ([below](#listed-for-friends)).
- If Discord shares your profile and no friends list, AudioMosh says so and offers **Ask Discord again**. You stay signed in as you were unless the new sign-in works.
- If AudioMosh cannot read the list just then, it reads it when you next open the lobby.
- A line of text appears when something needs your attention, such as a sign-in service that AudioMosh cannot reach, or a wrong clock.

### What is shared

AudioMosh asks Discord for two things. `identify` gives your user id, username, display name and picture. `relationships.read` gives your friends list, with each friend's id, name and picture. It gives no online status. AudioMosh never sees your password.

### Where it is kept

Two files in the app config folder, beside `identity.key`:

- `discord.json` holds the sign-in: the tokens Discord gave, your profile and your pass. Treat it like a password.
- `friends.json` holds your friends list.

The token goes only to Discord and to AudioMosh's pass service, `api.audiomosh.party`. The app sends the service the token with this computer's public AudioMosh key, and gets back a pass: a signed note that this Discord account holds that key. A request for a pass stores nothing. No other person in a room gets your token.

### Listed for friends

**List this device for Discord friends**, under **Account**, is on when you sign in. While it is on, the app sends the service the same two things at sign-in and when you open the lobby, at most once in 5 minutes, and tries again 5 minutes after one that failed. The service keeps this device's key for 7 to 8 days after the last time, filed under a scrambled form of your Discord account, and answers with the keys of your Discord friends who are listed. It keeps no name, friends list or room (`services/api/README.md`, The friend directory). Turning the switch off removes this device and stops this. Friends whose app already met this device can still find it, and backups at our host can hold the scrambled entry for 30 more days.

### Sign out

Click **Sign out** under **Account**. AudioMosh deletes `discord.json` and `friends.json` and shows you signed out at once. Then it removes every device of your account from the sign-in service and revokes its access at Discord. If the service cannot be reached, its entries run out within 8 days. Discord revokes an application's access for your whole account, so another computer signed in with the same account is signed out too, the next time it renews. If Discord cannot be reached, take the access back yourself: open Discord's **User Settings**, **Authorized Apps**, and remove AudioMosh.

### Developer Portal setup

This is for the application of "Once: create the Discord application" above.

1. Open the application in the Developer Portal, then **OAuth2**.
2. Under **Redirects**, add `http://127.0.0.1/callback` and save. Discord accepts any port on this address. List only loopback addresses and, for [the invite page](#sign-in-on-the-invite-page), exactly `https://audiomosh.party/join/discord/`, because the pass service gives a pass to whoever brings a token of this application. Add the page's address only once the owner has decided about the token that publishes `audiomosh.party` (below).
3. Turn **Public Client** on and save.
4. Do not create or copy a client secret. The app has none.

### Check sign-in by hand

The pass service is live at `api.audiomosh.party` (`services/api/README.md`). If it is down, expect the line that says AudioMosh cannot reach it.

1. **Sign in.** Click **Sign in with Discord** and approve in the browser. AudioMosh shows your picture, name, username and friends count. Restart AudioMosh. You are still signed in.
2. **Sign out.** Click **Sign out**. The button comes back. Restart AudioMosh. You are still signed out.
3. **Decline.** Click **Sign in with Discord**, then decline on Discord's page. AudioMosh says why and offers the button again.
4. **Cancel.** Click **Sign in with Discord**, then **Cancel** in AudioMosh. The button comes back at once.
5. **Profile only.** When Discord gives no friends list, **Account** says so and offers **Ask Discord again**. If you cannot make Discord withhold the list, the Storybook story **Screens, Discord settings, Profile Only** shows the screen.
6. **A friend's account.** Ask a friend who does not own the application to sign in on their computer. Discord says `relationships.read` needs its approval, and until this check it has been tried with the owner's account only. Their friends count must show.

## Sign in on the invite page

A friend who only uses the invite page can sign in with Discord there. From then on the page shows its pass when it joins, so a host who is their Discord friend, with **Friends can walk in** on, lets them in with no knock. The room shows them the verified mark. A signed-in visitor also sees which Discord friends have AudioMosh open, with or without an invite in the link, and listens to their rooms from there. The host's app needs no change. `docs/design/discord-friends.md`, "Sign in on the invite page", has the design of the sign-in, and `docs/design/friend-directory.md`, "The web page", that of the list.

`LIVE` in `site/join/signin.js` switches sign-in on. It was off until the owner had done the Developer Portal step and the pass service answered the page. Off, no page shows the button or the line below.

The button shows only at `https://audiomosh.party`, where the app writes invite links. Links from AudioMosh 0.5.1 and older open the `github.io` address, where it never shows. So the page at the old address shows a line above **Listen in the browser** instead: **Want to skip waiting in your Discord friends' rooms? Sign in with Discord at audiomosh.party.** Its link carries the same invite to the new address, in the part after `#`, which no server sees. It adds `?signin` before the `#`, so the page it opens puts sign-in first. The mark is in the query because an older copy of the page and the app's join box take nothing but the ticket after `#`, so both still take this link.

Nobody has signed in a real Discord account on the page. The automated tests stand in for Discord and run the pass service's own code with a test key.

### What the friend sees

- Signed out: above **Listen in the browser**, the line **Discord friends walk in without waiting.**, **Sign in with Discord**, and what signing in shares.
- Signed out on the page with no invite, `https://audiomosh.party/join/`: the downloads as before, and **Sign in with Discord to see friends' rooms** with what signing in shares.
- Signed out, having followed the old address's link: **Sign in with Discord first**, the button in the page's purple, and **Your Discord friends' rooms let you in without waiting.** **Listen in the browser** stays below. After signing in the page adds **Now press Listen in the browser.** until they press it.
- Waiting to be let in, signed out: under **Waiting for the host to let you in…**, the line **Sign in with Discord to skip this wait in your Discord friends' rooms.**, **Sign in with Discord** and what signing in shares. While a sign-in is under way, **Waiting for Discord in the other window…** and **Cancel**, or **Signing in…**, take the button's place. Signing in there leaves the wait and joins again at once, so a Discord friend of the host is let in with nothing else pressed. Anyone else waits again. A sign-in that is cancelled or fails leaves the wait as it was. A visitor who knocked signed in sees no such offer.
- In the player, **Signed in as** and their name, or **Not signed in with Discord.** Signed in after joining, the line adds **This host has not checked it. Discord friends can leave and join again to use it.** A host that left a shown pass unchecked gets the first sentence alone. Signed out in the room, it reads **Signed out of Discord. This host shows you as signed in until you leave.**
- A browser that cannot sign in reads **Update your browser to sign in with Discord. This one lacks** and what is missing (Ed25519 in Web Crypto, or BroadcastChannel), where the button would be.
- After the click, Discord opens in a window of its own. The page says **Waiting for Discord in the other window…** and offers **Cancel**. Cancel forgets the attempt. It cannot close Discord's window, so the friend closes it.
- Signed in: their Discord picture, **Signed in as** and their name, and **Sign out**. In the room, the host line adds **Signed in with Discord.** once the host has checked the pass.
- In the last day of the pass, **Sign in again**, which runs the same sign-in.
- A Discord error that is not the friend's own refusal reads **Discord sign-in did not work. Try again.**
- If Discord refuses the whole sign-in over the friends list, the page says **Discord did not share your friends list. Sign in again to go on without it.** The next press signs in without it.
- The host's app drops a knock after 120 s, and a first Discord sign-in with two-factor authentication can take longer. The page then says **The host did not answer. Try again.**, **Signed in as** and their name once they have finished, and **Join**. One more press joins with the pass.

### The friends list

Signed in, the page shows **Friends** below the sign-in, or below the invite's buttons.

- A friend in a room shows as that room with its headcount. **Listen** shows where the host is your friend, has **Friends can walk in** on and counts you as a friend. It joins in the browser, listen only, with no link, no name to type and no knock. A room you cannot walk into says **Ask for an invite link to join.** A friend with AudioMosh open and no room shows **Has AudioMosh open**. A friend whose app did not answer is not shown.
- **Look again** asks the same devices again. It is off for 20 s after each time. A friend keeps showing through three times without an answer.
- **Find new friends** runs the Discord sign-in again. That is the only way the page learns of a friend who signed in after you did.
- If you signed in before the page had the list, or Discord gave no list, **See friends' rooms** takes its place.
- While another tab of the browser is listening, the list says so and does not ask. Asking would cut that tab's room off.
- A friend who only uses the page shows in nobody's list: the page asks, and answers no one.

### What is shared, and where it is kept

The page asks Discord for `identify` and `relationships.read`: the account's id, username, display name and picture, and the friends list with each friend's id and name. It reads no email. Discord may give the first alone, and then there is sign-in and no list. The host decides who is a friend, and learns the Discord id from the pass.

To get the list, the page sends Discord's token and this browser's public AudioMosh key to `api.audiomosh.party`, which files the key for 7 to 8 days so that friends' apps and pages can find it, and answers with the keys of your Discord friends who are filed (`services/api/README.md`, The friend directory). The page then asks those devices directly, through n0's relays.

The browser keeps two records in `localStorage`, beside the page's key:

- `audiomosh.web.discord`: the pass, its expiry, the display name, the picture's id and whether Discord gave the list.
- `audiomosh.web.friends`: the name, Discord id and device keys of each friend the service listed. The rest of the friends list is not kept.

It keeps them until sign out or until the pass expires, 7 days at most. It never keeps Discord's token, so the page cannot read the list again by itself. The token goes only to Discord and to `api.audiomosh.party`.

**Sign out** removes both records from the browser at once, and then takes the browser's key out of the sign-in service. If the service cannot be reached, the page says so, and the key runs out within 8 days. Once that request has started, the page asks the browser to finish it even if you close or reload the tab. A tab closed or reloaded before it could start, right after the press, leaves the key there until it expires, 7 to 8 days after the last sign-in. Sign out cannot end a copy of the pass that someone already took. Only the pass's expiry does that. The page does not revoke the token at Discord, because Discord would then sign the friend's desktop app out too.

### Developer Portal step

The owner adds one redirect, and only once the owner has decided about the token that publishes `audiomosh.party` (`docs/design/discord-friends.md`, "What this costs"). `LIVE` in `signin.js` is turned on only after this step.

1. Open the application in the Developer Portal, then **OAuth2**.
2. Under **Redirects**, add exactly `https://audiomosh.party/join/discord/` and save.
3. Check that **Public Client** is still on. Create no client secret.

### Check web sign-in by hand

You need two Discord accounts that are friends, A and B. A hosts in AudioMosh, signed in. B uses a browser on another computer and needs no app. A third account, C, that is not A's friend, is needed for step 8. B and C each use a private window or a fresh browser profile: a browser that A once admitted from a knock is remembered by A's app and would skip the knock in steps 3, 6, 7 and 8.

Before you start: the redirect above is added, `LIVE` is `true` in the published `signin.js`, `npm run probe` in `services/api` passes against the live service, and `https://audiomosh.party/join/` serves this page.

1. **The host.** A opens **Settings**, **Discord** and checks that **Account** is signed in and counts B, and that **Friends can walk in** is on. A hosts a room and plays something. In **Invite links**, A ticks **Ask me before letting people in** and presses **Copy link**.
2. **The link.** A sends B the link. B opens it. If A's AudioMosh is 0.5.1 or older, the link opens the old `github.io` address, where the page says **Want to skip waiting in your Discord friends' rooms? Sign in with Discord at audiomosh.party.** above **Listen in the browser**, and B follows that link. At `audiomosh.party` the page shows **Open AudioMosh**, then **Sign in with Discord first** with a purple **Sign in with Discord**, then **Listen in the browser**. The address bar shows nothing after `/join/`.
3. **Signed out.** B presses **Listen in the browser**, types a name and presses **Join**. The page says **Waiting for the host to let you in…** and offers **Sign in with Discord** under that line, with **Not signed in with Discord.** below the button. B presses **Leave**. A must not press **Deny**: a denial keeps B out for 10 minutes.
4. **Sign in.** B presses **Sign in with Discord**. A window opens on Discord's page, which asks to see B's profile and friends list and nothing about email. B authorizes. The window then says **Done. You can close this window.** (some browsers close it by themselves). The invite page shows B's picture and **Signed in as** with B's name, and **Now press Listen in the browser.** if B has not pressed it yet. If the window says something else, write down what it says.
5. **Walk in.** B presses **Join**. B is in the room with no knock and hears the music. The page says **A is hosting. Signed in with Discord.** with A's name. A sees no knock card, sees B with the verified mark, and sees a notice that B joined from a new device.
6. **Sign out.** B presses **Leave**, then **Sign out**. The button comes back. B presses **Join**. The page says **Waiting for the host to let you in…** again. B presses **Leave**.
7. **Sign in while waiting.** B presses **Join** again. While the page waits, B presses **Sign in with Discord** under the waiting line and authorizes. With nothing else pressed, the page says **Signed in. Joining again…**, and B is in the room and hears the music. A's knock card goes away by itself. B presses **Leave**, then **Sign out**.
8. **Not a friend.** C opens the link in another browser, signs in and presses **Join**. C waits to be let in, as anyone does. If A admits C, the room shows C with the verified mark.
9. **Decline.** B presses **Sign in with Discord**, then cancels on Discord's page. The page says **Discord sign-in was cancelled.** and offers the button again.
10. **Cancel.** B presses **Sign in with Discord**, then **Cancel** on the invite page. The button comes back at once. Finishing in Discord's window afterwards changes nothing.
11. **Renewal.** B signs in, then in the browser's console runs the line below and opens the link again. The page offers **Sign in again**. B presses it. Discord asks again, B authorizes, and **Sign in again** goes away.

    ```js
    const r = JSON.parse(localStorage['audiomosh.web.discord']); r.expires_at_ms = Date.now() + 3600000; localStorage['audiomosh.web.discord'] = JSON.stringify(r);
    ```

12. **The desktop app.** If B also has AudioMosh signed in with the same account, it is still signed in after step 6, also after a restart.

Try steps 4, 5 and 7 in Chrome, Firefox and Safari. Only Chromium has run them, against the stand-in. Firefox and Safari have their own rules for audio after a pop-up, which step 7 checks.

### Check the web friends list by hand

Nobody has run this with real accounts. It takes two people, A and B, friends on Discord. A hosts in AudioMosh, signed in, with **List this device for Discord friends** and **Friends can walk in** on. B uses a browser on another computer and needs no app. The page at `https://audiomosh.party/join/` must be one that has the list.

1. **The host.** A hosts a room and plays something. Wait until A's app has checked in: it does at sign-in and when the lobby opens.
2. **No invite.** B opens `https://audiomosh.party/join/` with nothing after it. The page shows **Sign in with Discord to see friends' rooms** and what signing in shares.
3. **Sign in.** B presses it. Discord's page asks to see B's profile and friends list. If it shows an error instead, write it down: it says which way Discord refuses the list. B authorizes.
4. **The list.** Under **Friends**, within about 20 seconds, B sees **A's room**, its headcount and **Listen**. If it does not show, press **Look again** once it is on.
5. **Listen.** B presses **Listen**. B is in the room and hears the music, with no link, no name and no knock. A sees that B joined from a new device, with the verified mark.
6. **Look again while listening.** B presses **Look again**. The music goes on without a break, and the headcount reads 2.
7. **Another tab.** With B still listening, B opens the page in a second tab. It says **You are listening in another tab.** The first tab's music goes on.
8. **Walk in off.** B presses **Leave**. A turns **Friends can walk in** off. B presses **Look again**. The room says **Ask for an invite link to join.** A turns it on again.
9. **With an invite.** A sends B an invite link. B opens it. The page shows the invite's buttons and the **Friends** list under them.
10. **Find new friends.** C, a friend of B on Discord, signs in to AudioMosh now and opens the lobby. B presses **Find new friends** and authorizes. C shows in the list.
11. **Sign out.** B presses **Sign out**. The list goes, and the page offers sign-in again. Nothing changes for A, because the page shows in nobody's lobby.
12. **Firefox and Safari.** Try steps 3, 5 and 7 in both.

If a step fails, note the step and the time, and what the page said. The page logs no pass, token, key or Discord id.

## Friends in the lobby

While you are signed in and your pass is in date, the lobby shows a slim rail of your Discord friends who have AudioMosh open. A friend in a room shows as that room, with its headcount. **Join** shows when the room's host is your friend, has **Friends can walk in** on, and counts you as a friend. Join takes you into the room with no link and no knock. When the host is your friend and has **Friends can walk in** off, the room says **Ask to join**: you wait, the host sees a card with your Discord name, and lets you in or not. A host on an AudioMosh from before this cannot be asked, and the app then says that the room is not letting friends in. A room where your friend is a guest of someone you do not know also says **Ask to join** while its host lets members' friends ask, and only then: your app gets the way to the host from your friend's app, and the host sees your knock and lets you in or not. Any other room says **Ask for an invite link to join.**

### Who shows

- Only friends whose app is answering. A friend whose app is closed does not show. Discord gives no online status, and no server holds one: your app connects to each friend's app directly while your lobby is open, and that app tells it each change. A room that opens or closes, its headcount and **Friends can walk in** show within a couple of seconds. A friend who quits goes within about 5 seconds, and one whose computer drops off the network within about 13.
- A friend on an AudioMosh from before this is asked every 20 seconds instead, so their changes take up to 20 seconds to show, and they go within a minute of quitting.
- Only friends whose AudioMosh your app knows where to find. Your app gets a friend's device from the sign-in service while they are listed, so two friends who never shared a room see each other. It also learns a device when that friend walks into a room you host, or when their app asks yours.
- The rail is off while you are signed out, while your pass is out of date, and while you are in a room. In a room your app still answers friends who ask, so they see your room.

Names and pictures in the rail are the ones Discord gave for your friends list. A friend's app cannot change them.

### What others can learn

While you are listed, every Discord friend of yours who signs in can get this computer's AudioMosh device key, and with it your IP addresses while your lobby is open or you are in a room.

AudioMosh answers friends and gives everyone else the same silence. Someone who is not your friend, but already holds this computer's AudioMosh device key, for example from an old invite link or a room you shared, can still connect to it while your lobby is open or you are in a room. From that alone they can learn:

- that AudioMosh is running
- your IP addresses, as someone who dials a room's host can
- whether your app holds a pass, from how a silent connection ends

While your lobby is open, your app also publishes its home relay under that key, as a room does. Before friends in the lobby, an app that sat in the lobby could not be reached at all, so for the lobby all of this is new.

While your lobby is open, your app also sends your pass, and so your Discord id, to each device it has for a friend on your list, whether or not that device's owner lists you back. It sends the pass every 20 seconds until that device's app keeps the connection open to tell yours each change. An app from before this never does. Neither does a friend's app that already tells as many devices as it can, or yours past the 64 it listens to. Those devices get your pass every 20 seconds for as long as your lobby is open.

### Check friends by hand

Nobody has run this with two real accounts. The automated tests use stand-ins for Discord and the sign-in service. It takes two people, A and B, friends on Discord, who have **never shared a room**, each on the development build with a fresh config folder.

1. **Sign in.** Both sign in. **Settings**, **Discord**, **Account** shows **List this device for Discord friends** ticked, with its text, and a friends count that includes the other person.
2. **First contact.** Both sit in the lobby. Within two minutes each rail shows the other with **Has AudioMosh open**. If only one side shows, wait one more minute: the other side learns the device from the first ask.
3. **Walk in.** A hosts a room. Within a couple of seconds B's rail shows **A's room** with **Join**. B presses it and is in, with no link and no knock. A sees that B joined from a new device.
4. **Walk in off.** B leaves. A turns **Friends can walk in** off. Within a couple of seconds B's rail shows A's room with **Ask to join** in place of Join. B presses it and sees the waiting screen. A gets a card that says B's typed name wants to join, then **Discord friend** and B's Discord name, with **Admit** and **Deny** and no **Turn off this link**. A presses **Admit** and B is in the room with the verified mark. B leaves and rejoins from recent rooms: no second card. A turns the setting on again.
   If step 3 or 4 fails, write down three things, because each names a different cause: what B's card for the room says (**Join**, **Ask to join** or **Ask for an invite link to join.**), whether A hosts that room or is a guest in it, and the words under the lobby after B presses. **Could not reach that room.** means B's app did not find A's by its key alone, which no test here can try: the tests dial a loopback address.
5. **Switch off.** B unticks **List this device for Discord friends**. A still sees B, because A's app already met B's device. That is expected.
6. **A friend who signs in later.** C, a friend of B on Discord who has never shared a room with B, signs in with a fresh config folder. C does not see B. B ticks the switch. With both in the lobby, C sees B within two minutes.
7. **Sign out.** B signs out. C signs out and in again with a fresh config folder. C does not see B.
8. **Not a friend.** D is no friend of A on Discord: D never shows for A, and A never for D.
9. **Quit.** With A and B in the lobby and each in the other's rail, A quits AudioMosh. B's rail drops A within about 5 seconds.

If a step fails, note the step and the time, and send both computers' logs. The logs hold no pass, token, key or Discord id.

### Check Ask to join through a friend by hand

Nobody has run this with real accounts. It takes three people on the development build. A hosts. B is A's guest. C is B's friend on Discord and is **no friend of A's** and has never shared a room with A. All three are signed in.

1. **The host's switch.** A opens **Settings**, **Rooms**, **Hosting** and checks that **Members' friends can ask to join** is ticked. A hosts a room and sends B an invite link. B joins.
2. **The card.** C sits in the lobby. Within a couple of seconds C's rail shows **A room with B**, with its headcount and **Ask to join**. It names no host.
3. **Ask.** C presses **Ask to join** and sees the waiting screen. A gets a card that says C's typed name wants to join, then **Member invite**, with **Admit** and **Deny**. B sees nothing.
4. **Admit.** A presses **Admit**. C is in the room, with the verified mark that anyone signed in has.
5. **Cancel.** C leaves and presses **Ask to join** again, then **Cancel** at once. C is back in the lobby, A's card goes within a few seconds, and C can press **Ask to join** again straight away.
6. **Deny.** C leaves, asks again, and A presses **Deny**. C's lobby says that the host did not let them in, and says it again at C's next press for 10 minutes.
7. **Switch off.** A unticks **Members' friends can ask to join**. Within a couple of seconds C's card says **Ask for an invite link to join.** in place of the button. A ticks the switch again and **Ask to join** comes back within a couple of seconds.
8. **A friend of the host.** D is a friend of both A and B on Discord. With A's **Friends can walk in** on, D's rail shows **A's room** with **Join**, and D walks in with no card on A's screen. With it off, D's rail shows **Ask to join**, and A's card says **Discord friend** and D's Discord name.
9. **An older app.** If B runs an AudioMosh from before B's app could say whether it holds the host's code, C's rail shows **Ask for an invite link to join.** for that room, whatever A's switch says.

If a step fails, write down: what C's card says, whether A's switch is ticked, which of the three is signed in, and the words under C's lobby after the press. **That room is no longer open to you.** means C's app got no way to the host from B's app: B's app gave none, or B left the room in that moment. **Could not reach that room.** means C's app did not find A's by its key alone, which no test here can try.

### Check Invite friends by hand

Nobody has run this with real accounts. The same three people: A hosts with **Members' friends can ask to join** ticked, B is A's guest, C is B's friend and no friend of A's, and C sits in the lobby.

1. **The host invites.** A presses **Invite friends** in the room's top bar. The list has **Online** with each of A's friends who has AudioMosh open and says where they are, and **Not online** with **Copy link** beside each of the others. A presses **Invite** beside a friend: the button becomes **Invited**, and that friend's lobby shows a card, **A invited you to their room**, with the headcount, **Join** and **Not now**. **Join** walks them in.
2. **A member invites.** B presses **Invite friends** and **Invite** beside C. C's lobby shows **B invited you to a room**, the headcount, and **You may need to wait for the host to let you in.**
3. **The friend joins.** C presses **Join** and waits. A gets a knock card for C that says **Member invite**. A presses **Admit** and C is in.
4. **Not now and mute.** B invites C again. C presses **Not now**: the card goes. B invites once more and C opens the card's menu and presses **Mute invites from B**: no further card from B shows.
5. **The host's switch off.** A unticks **Members' friends can ask to join**. B's **Invite friends** says **The host has not let members invite friends.** and its **Invite** buttons are off.
6. **Signed out.** B signs out of Discord and opens **Invite friends**: it says **Sign in with Discord to see which friends have AudioMosh open.**
7. **A full room.** With 16 in the room, **Invite friends** says **Room is full. You can invite a friend when someone leaves.**

If a step fails, write down who pressed what, what the card or the list said, and whether A's switch was ticked.
