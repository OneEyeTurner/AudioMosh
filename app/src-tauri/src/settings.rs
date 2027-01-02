//! The user's settings: one JSON file in the app's config folder. Loading reads the file field
//! by field: a missing or invalid field takes its default, so a file from an older or newer
//! version still loads. A file that is not a JSON object is moved aside under a new name, never
//! deleted, and the UI says so once. A file with no valid avatar gets a random alien, saved at
//! once, so the room sees the same alien every time.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mosh_core::avatar::{AVATAR_BYTES, Avatar};
use mosh_core::chatter::Chatter;
use mosh_core::latency::Buffer;
use mosh_core::look::{Look, MAX_LOOK_BYTES};
use mosh_core::looks::{Laser, Looks};
use mosh_core::mark::StageMark;
use mosh_core::saucer::{Saucer, SaucerLook};
use mosh_core::temper::{Finish, Step, Temperament, Tint, TintColor};
use mosh_core::turns::MAX_BLOCK_SLOTS;
use mosh_core::wire::{MAX_TURN_MS, MIN_TURN_MS, valid_name};
use mosh_engine::NUDGE_MS;
use mosh_engine::fetch::Browser;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, State};

use crate::commands::{MAX_APPS, MAX_TEXT, Res, text_ok};
use crate::update::Channel;
use crate::view::ModeName;

/// The loudest a stream may play, in percent. The mixer takes gains up to 2.
pub const MAX_VOLUME: u32 = 200;
const MIN_TURN_SEC: u64 = MIN_TURN_MS / 1000;
const MAX_TURN_SEC: u64 = MAX_TURN_MS / 1000;
/// The limits the library offers for kept downloads, in GB of 1024 MiB.
pub const LIBRARY_CAPS_GB: [u32; 4] = [1, 2, 5, 10];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// The accent colors `app.css` defines, each checked for contrast in both themes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Accent {
    #[default]
    Violet,
    Blue,
    Teal,
    Rose,
}

/// Whether animations play. `System` follows the system's reduced motion setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Motion {
    #[default]
    System,
    Reduce,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextSize {
    #[default]
    Normal,
    Large,
}

/// How the stage card draws its seven bars. This device's choice only, so it never goes on the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BarStyle {
    #[default]
    Bars,
    Mirror,
    Peaks,
    Wave,
}

/// The sequence a round robin room you host starts with. The sequencer's Custom rows belong to
/// one room, so Settings keeps only the presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RrPreset {
    #[default]
    InTurn,
    Snake,
    Shuffle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RrSlot {
    #[default]
    Song,
    Time,
}

/// The "A long song ends after" choices, in minutes.
pub const LONG_SONG_MINUTES: [u8; 6] = [5, 8, 10, 15, 20, 30];

/// Whose pick the other members' aliens wear on stage here. This device's choice only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OthersMarks {
    /// Each member's own pick.
    #[default]
    Theirs,
    /// The ring for everyone else, for a quieter room. Your own mark always shows.
    Ring,
}

/// How many looks a member can save to wear again.
pub const SAVED_LOOKS: usize = 3;
/// The longest name of a saved look, in characters.
pub const MAX_LOOK_NAME: usize = 24;

/// A look the member saved under a name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedLook {
    pub name: String,
    pub look: Look,
    /// The saucer look saved with it: `Some(Some(_))` for a slot saved with a saucer of its own,
    /// `Some(None)` (`null` in the file) for one saved with the saucer drawn from the alien, and
    /// None (no key) for one saved before the saucer look, which says nothing of the saucer, so
    /// wearing it keeps the one flying.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "said"
    )]
    pub saucer_look: Option<Option<SaucerLook>>,
}

/// A key that is there, `null` included, as `Some`; serde's `default` makes a missing one None.
fn said<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// How far this member moves what it hears of the stage, in ms: a whole number of
/// [`Nudge::STEP_MS`] within [`NUDGE_MS`]. Any other number reads as the nearest one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "f64", into = "i16")]
pub struct Nudge(i16);

impl Nudge {
    const STEP_MS: f64 = 10.0;
}

impl From<f64> for Nudge {
    fn from(ms: f64) -> Self {
        let stepped = (ms / Self::STEP_MS).round() * Self::STEP_MS;
        Nudge(stepped.clamp((*NUDGE_MS.start()).into(), (*NUDGE_MS.end()).into()) as i16)
    }
}

impl From<Nudge> for i16 {
    fn from(nudge: Nudge) -> i16 {
        nudge.0
    }
}

/// Which look the stage card shows. `Bars` means the style in `Settings::stage_bars`; the others
/// are the canvas visuals. A field of its own beside `stage_bars`, whose enum older builds read and
/// reset when it holds a variant they do not know. This device's choice only, so it never goes on
/// the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageVisual {
    Bars,
    Ribbons,
    Halo,
    Moons,
    Sparks,
    Aurora,
    River,
    #[default]
    HaloRibbons,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// The name the lobby offers when you host or join. Empty until you choose one.
    pub name: String,
    /// The output device. None plays to the system default.
    pub output: Option<String>,
    /// The volume each stream off stage starts at, in percent, 0 to [`MAX_VOLUME`]. The app hears
    /// only the stage, which plays at `stage_level`. A file with no `stageLevel`, as 0.4.0 wrote
    /// it, starts `stage_level` at this.
    pub volume: u32,
    /// The mode a room you host starts in.
    pub host_mode: ModeName,
    /// The length of one time slot of round robin, in seconds, for time slots and for a 0.4.0
    /// host, which reads it as the length of the whole turn.
    pub turn_sec: u64,
    pub rr_preset: RrPreset,
    /// The preset's count of slots a block plays, 1 to 9.
    pub rr_each: u8,
    /// Whether a slot is a song or a stretch of `turn_sec`. A file from a build without turns
    /// that follow the song reads as song slots.
    pub rr_slot: RrSlot,
    /// "A long song ends after", in minutes: one of [`LONG_SONG_MINUTES`].
    pub rr_long_song_min: u8,
    /// With time slots: cut the song when the time is up.
    pub rr_cut: bool,
    /// Whether the share sheet ticks the apps you shared last time.
    pub remember_share: bool,
    /// The apps you shared last time, by name. Empty when `remember_share` is off.
    pub last_apps: Vec<String>,
    pub theme: Theme,
    pub accent: Accent,
    /// Album art: the accent follows the cover of the song on stage, and shows violet while the
    /// stage has none. A field of its own, not an `Accent`, so older builds still read `accent`.
    pub album_accent: bool,
    /// "Background reacts to the music": with Album art on, a glow rises in the room's backdrop
    /// with the bass of the stage. On by default.
    pub background_reacts: bool,
    pub motion: Motion,
    pub text_size: TextSize,
    /// How the stage card draws its bars, when `stage_visual` is `Bars`.
    pub stage_bars: BarStyle,
    /// The look of the stage card: the bars in `stage_bars`, or one of the canvas visuals. A new
    /// file shows Halo + Ribbons.
    pub stage_visual: StageVisual,
    /// Whether Discord shows AudioMosh on the user's profile while they are in a room.
    pub discord_presence: bool,
    /// Whether a host lets Discord friends ask to join, through an ask-first invite. It holds the
    /// user's own choice only while `discord_join_set` is true; `join_button` says what applies.
    pub discord_join: bool,
    /// The user ticked or unticked "Put a Join button on my profile" themselves. A field of its
    /// own, since older builds read `discord_join` and drop this one.
    pub discord_join_set: bool,
    /// "Members can put Join on their profiles too": a host sends its members its join code. On by
    /// default. `join_members` says when it applies.
    pub discord_join_members: bool,
    /// "Members' friends can ask to join": a host keeps an invite its members hand their own
    /// Discord friends, who knock. On by default.
    pub member_invites: bool,
    /// "Friends can walk in": a Discord friend of the host joins without a knock while the room has
    /// space. On by default. Whether the host is signed in is not part of this setting.
    pub friends_walk_in: bool,
    /// "List this device for Discord friends": while signed in, the app files this device's key
    /// in the friend directory (`docs/design/friend-directory.md`). On by default.
    pub friends_find_me: bool,
    /// The alien the room shows beside your name. A first run draws one at random.
    pub avatar: Avatar,
    /// The alien's full look, 19 bytes. `avatar` holds the nearest old alien, for builds that
    /// know no more than that.
    pub look: Look,
    /// Looks saved to wear in one click: three places, each empty or named.
    pub saved_looks: [Option<SavedLook>; SAVED_LOOKS],
    /// Which builds the updater follows: stable releases, or the dev builds of `main`.
    pub update_channel: Channel,
    /// "Save every download to my library": songs downloaded from links stay in the library
    /// after they play. Off by default, so a download is deleted once its entry is done with it.
    pub keep_downloads: bool,
    /// The size kept downloads may take before the library warns, in GB. None warns never.
    pub library_cap_gb: Option<u32>,
    /// How often your alien speaks on its own. Off also hides the other aliens' quips and
    /// answers here; typed words and reactions still show.
    /// Written from `temperament.chatty` on every save, so older builds read how chatty this
    /// alien is; on load a `chatter` that disagrees with the temperament wins (an older build
    /// changed it).
    pub chatter: Chatter,
    /// The five traits that change what your alien does: how chatty, excitable, easy to win over,
    /// how hard it dances and how sassy.
    pub temperament: Temperament,
    /// How your bubbles are tinted. The feeling's own color always shows.
    pub bubble_tint: Tint,
    /// Whether the room's speech bubbles show here: typed words, quips and answers. Reactions
    /// show either way.
    pub bubbles: bool,
    /// Whether every member may press Next, Previous and Play/Pause on the players this member
    /// shares. The host and this member always may. Off by default.
    pub room_control: bool,
    /// Whether a room on macOS reminds the user that a Discord screen share with audio would also
    /// broadcast AudioMosh's playback. AudioMosh cannot tell on macOS whether one is live.
    /// Closing the reminder turns this off. On by default.
    pub discord_share_reminder: bool,
    /// The mark your alien wears while it is on stage, for everyone in the room. A field of its
    /// own beside `avatar`, which refuses unknown keys. The ring until you pick another.
    pub stage_mark: StageMark,
    /// The saucer your alien flies over the room, for everyone in it. None until you build one:
    /// the room then flies the one your alien's looks give (`Saucer::from_alien`).
    pub saucer: Option<Saucer>,
    /// The saucer with every part, over `saucer`: written in Looks bytes 25 to 37. None without a
    /// `saucer`, and the room then flies `SaucerLook::from_old(saucer)`.
    pub saucer_look: Option<SaucerLook>,
    /// Whether the other members' aliens wear their own marks here, or just the ring.
    pub others_marks: OthersMarks,
    /// "Show the room when I'm in a menu": while a full-screen menu covers the room, the room
    /// sees which one, never what is in it. On by default.
    pub menu_presence: bool,
    /// This member's laser, by its byte in the app's list of types. This device's choice only.
    pub laser_type: u8,
    /// The mark this member's laser leaves, by its byte in the app's list of impacts.
    pub laser_impact: u8,
    /// This device's level for the stage, in every mode, in percent, 0 to [`MAX_VOLUME`]. It never
    /// goes on the wire. A field of its own, which 0.4.0 does not know and ignores.
    pub stage_level: u32,
    /// "Park the aliens": no saucer leaves its place. This device's choice only, never on the
    /// wire. A field of its own, so older builds ignore it. Off by default.
    pub park_aliens: bool,
    /// "Keep aliens off the controls": saucers fly behind buttons and text. This device's choice
    /// only, never on the wire. A field of its own, so older builds ignore it. On by default.
    pub aliens_off_controls: bool,
    /// "Hide automated messages": while on, the chat history lists only typed words and reactions
    /// a member sent, and hides quips and replies. This device's choice only, never on the wire.
    /// A field of its own, so older builds ignore it. Off by default.
    pub chat_hand_only: bool,
    pub youtube_sign_in: bool,
    pub youtube_browser: Browser,
    /// "Hear it with the room": while an app I share is on stage, I hear it when my friends do.
    /// Like `nudge_ms` and `buffer`, this device's choice only, never on the wire, and a field of
    /// its own, so older builds ignore it. Off by default.
    pub hear_with_room: bool,
    pub nudge_ms: Nudge,
    /// How much of the music is buffered before it plays here.
    pub buffer: Buffer,
}

impl Settings {
    pub fn sign_in(&self) -> Option<Browser> {
        self.youtube_sign_in.then_some(self.youtube_browser)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            name: String::new(),
            output: None,
            volume: 100,
            host_mode: ModeName::Open,
            turn_sec: 60,
            rr_preset: RrPreset::default(),
            rr_each: 1,
            rr_slot: RrSlot::default(),
            rr_long_song_min: 10,
            rr_cut: false,
            remember_share: true,
            last_apps: Vec::new(),
            theme: Theme::default(),
            accent: Accent::default(),
            album_accent: true,
            background_reacts: true,
            motion: Motion::default(),
            text_size: TextSize::default(),
            stage_bars: BarStyle::default(),
            stage_visual: StageVisual::default(),
            discord_presence: false,
            discord_join: false,
            discord_join_set: false,
            discord_join_members: true,
            member_invites: true,
            friends_walk_in: true,
            friends_find_me: true,
            avatar: Avatar::default(),
            look: Look::from_old(Avatar::default()),
            saved_looks: [None, None, None],
            update_channel: Channel::Stable,
            keep_downloads: false,
            library_cap_gb: None,
            chatter: Chatter::default(),
            temperament: Temperament::default(),
            bubble_tint: Tint::default(),
            bubbles: true,
            room_control: false,
            discord_share_reminder: true,
            stage_mark: StageMark::default(),
            saucer: None,
            saucer_look: None,
            others_marks: OthersMarks::default(),
            menu_presence: true,
            laser_type: 0,
            laser_impact: 0,
            stage_level: 100,
            park_aliens: false,
            aliens_off_controls: true,
            chat_hand_only: false,
            youtube_sign_in: false,
            youtube_browser: Browser::Firefox,
            hear_with_room: false,
            nudge_ms: Nudge::default(),
            buffer: Buffer::default(),
        }
    }
}

fn name_ok(name: &str) -> bool {
    name.is_empty() || valid_name(name)
}

/// A saved look's name, trimmed: the rule of other names, in 1 to [`MAX_LOOK_NAME`] characters.
fn look_name(name: &str) -> Option<&str> {
    let name = name.trim();
    (valid_name(name) && name.chars().count() <= MAX_LOOK_NAME).then_some(name)
}

fn output_ok(output: &Option<String>) -> bool {
    output.as_deref().is_none_or(text_ok)
}

fn turn_ok(sec: u64) -> bool {
    (MIN_TURN_SEC..=MAX_TURN_SEC).contains(&sec)
}

fn each_ok(each: u8) -> bool {
    (1..=MAX_BLOCK_SLOTS).contains(&each)
}

fn long_song_ok(min: u8) -> bool {
    LONG_SONG_MINUTES.contains(&min)
}

fn cap_ok(cap: &Option<u32>) -> bool {
    cap.is_none_or(|gb| LIBRARY_CAPS_GB.contains(&gb))
}

impl Settings {
    /// What this member tells the room: its stage mark, the alien it wears, its temperament, its
    /// bubble tint and its laser.
    pub fn looks(&self) -> Looks {
        let laser = Laser {
            kind: self.laser_type,
            impact: self.laser_impact,
        };
        let looks = Looks::new(
            self.stage_mark,
            self.saucer,
            self.temperament,
            self.bubble_tint,
            laser,
        )
        .with_alien(&self.look);
        match &self.saucer_look {
            Some(look) => looks.with_saucer_look(look),
            None => looks,
        }
    }

    /// The defaults with a random alien, as a first run or a reset gets them. The caller draws
    /// the bytes.
    pub fn fresh(random: [u8; AVATAR_BYTES]) -> Settings {
        Settings {
            avatar: Avatar::random(random),
            look: Look::from_old(Avatar::random(random)),
            ..Settings::default()
        }
    }

    /// Whether the profile gets the Join button. The user's own choice if they made one, else on
    /// for a member signed in with Discord. Only while presence is on.
    ///
    /// `discord_join == false` alone cannot say "never chose" from "chose off", so
    /// `discord_join_set` does: false is never chose, true with `discord_join` false is chose
    /// off. A file without the marker, as older builds write it, chose only if it says on.
    pub fn join_button(&self, signed_in: bool) -> bool {
        self.discord_presence
            && if self.discord_join_set {
                self.discord_join
            } else {
                signed_in
            }
    }

    /// Whether this host shares its join code with its members. Only while it is signed in with
    /// Discord and its own profile gets the Join button, so a signed-out host who ticked Join for
    /// its own profile shares nothing more.
    pub fn join_members(&self, signed_in: bool) -> bool {
        self.discord_join_members && signed_in && self.join_button(signed_in)
    }

    /// With presence off a chosen "on" goes back to "never chose", so a signed-out host needs
    /// its own opt-in again. A chosen "off" stays.
    fn normalize_join(&mut self) {
        if !self.discord_presence && self.discord_join {
            self.discord_join = false;
            self.discord_join_set = false;
        }
        // Only a tick makes it true, so "on" is always a choice, in a file edited by hand too.
        if self.discord_join {
            self.discord_join_set = true;
        }
    }

    /// The default gain for streams that hold no seat, as the mixer takes it.
    pub fn gain(&self) -> f32 {
        self.volume as f32 / 100.0
    }

    pub fn stage_gain(&self) -> f32 {
        self.stage_level as f32 / 100.0
    }

    /// Checks settings the UI sends, and trims the name. Says what is wrong with the first bad
    /// field.
    pub fn checked(mut self) -> Res<Settings> {
        self.name = self.name.trim().to_owned();
        if !name_ok(&self.name) {
            return Err(crate::commands::name_rule());
        }
        for saved in self.saved_looks.iter_mut().flatten() {
            match look_name(&saved.name) {
                Some(name) => saved.name = name.to_owned(),
                None => {
                    return Err(format!(
                        "A saved look's name must be 1 to {MAX_LOOK_NAME} characters, with no control or text direction characters."
                    ));
                }
            }
        }
        if !output_ok(&self.output) {
            return Err(format!(
                "The output device must be 1 to {MAX_TEXT} characters."
            ));
        }
        if self.volume > MAX_VOLUME {
            return Err(format!("The volume must be 0 to {MAX_VOLUME}%."));
        }
        if self.stage_level > MAX_VOLUME {
            return Err(format!("Your level must be 0 to {MAX_VOLUME}%."));
        }
        if !turn_ok(self.turn_sec) {
            return Err(format!(
                "The turn length must be {MIN_TURN_SEC} to {MAX_TURN_SEC} seconds."
            ));
        }
        if !each_ok(self.rr_each) {
            return Err(format!("Songs in a turn must be 1 to {MAX_BLOCK_SLOTS}."));
        }
        if !long_song_ok(self.rr_long_song_min) {
            let (last, rest) = LONG_SONG_MINUTES.split_last().expect("some choices");
            let rest: Vec<String> = rest.iter().map(u8::to_string).collect();
            return Err(format!(
                "A long song must end after {} or {last} minutes.",
                rest.join(", ")
            ));
        }
        if self.last_apps.len() > MAX_APPS || !self.last_apps.iter().all(|a| text_ok(a)) {
            return Err("The list of apps you shared last is not valid.".into());
        }
        if !cap_ok(&self.library_cap_gb) {
            return Err("The library limit must be 1, 2, 5 or 10 GB, or none.".into());
        }
        if !self.youtube_browser.here() {
            return Err("Pick a browser yt-dlp can read on this computer.".into());
        }
        if !self.remember_share {
            self.last_apps.clear();
        }
        self.normalize_join();
        if self.saucer.is_none() {
            self.saucer_look = None;
        }
        self.chatter = self.temperament.chatter();
        Ok(self)
    }
}

/// `key` of `obj` as a `T` that passes `ok`, or None.
fn field<T: DeserializeOwned>(
    obj: &Map<String, Value>,
    key: &str,
    ok: impl Fn(&T) -> bool,
) -> Option<T> {
    obj.get(key)
        .and_then(|v| T::deserialize(v).ok())
        .filter(|v| ok(v))
}

/// The bytes of a JSON array of numbers 0 to 255, at most [`MAX_LOOK_BYTES`] of them.
fn look_bytes(v: &Value) -> Option<Vec<u8>> {
    let a = v.as_array().filter(|a| a.len() <= MAX_LOOK_BYTES)?;
    a.iter()
        .map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok()))
        .collect()
}

/// A saved look from the file, or None when any part of it is not valid.
fn saved_look(v: &Value) -> Option<SavedLook> {
    let obj = v.as_object()?;
    let name = look_name(obj.get("name")?.as_str()?)?.to_owned();
    let bytes = look_bytes(obj.get("look")?)?;
    let look = Look::parse(&bytes, Look::from_old(Avatar::default()))?;
    // A bad saucer look leaves the saved look as it is, saying nothing of the saucer, as a
    // missing one does.
    let saucer_look = match obj.get("saucerLook") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => look_bytes(v)
            .and_then(|b| {
                SaucerLook::parse(
                    &b,
                    SaucerLook::from_old(Saucer::from_alien(&Avatar::default())),
                )
            })
            .map(Some),
    };
    Some(SavedLook {
        name,
        look,
        saucer_look,
    })
}

/// The temperament a file holds. Each trait is read on its own: a missing or bad one is the
/// middle, and unknown keys are ignored. `chatty` follows `chatter` when the file lacks it, and
/// when `chatter` names another level than `chatty` does, since an older build changed `chatter`
/// alone and the file's last word on how chatty the alien is stands.
fn read_temperament(obj: &Map<String, Value>, chatter: Option<Chatter>) -> Temperament {
    let traits = obj.get("temperament").and_then(Value::as_object);
    let step = |key: &str| traits.and_then(|t| field(t, key, |_: &Step| true));
    let mut t = Temperament {
        chatty: step("chatty").unwrap_or(Step::MID),
        excitable: step("excitable").unwrap_or(Step::MID),
        easy: step("easy").unwrap_or(Step::MID),
        party: step("party").unwrap_or(Step::MID),
        sass: step("sass").unwrap_or(Step::MID),
    };
    let chatty_known = traits.is_some_and(|o| field(o, "chatty", |_: &Step| true).is_some());
    if let Some(c) = chatter
        && (!chatty_known || c != t.chatter())
    {
        t.chatty = Temperament::from_chatter(c).chatty;
    }
    t
}

/// The bubble tint a file holds, each part read on its own.
fn read_tint(obj: &Map<String, Value>) -> Tint {
    let parts = obj.get("bubbleTint").and_then(Value::as_object);
    Tint {
        finish: parts
            .and_then(|p| field(p, "finish", |_: &Finish| true))
            .unwrap_or_default(),
        color: parts
            .and_then(|p| field(p, "color", |_: &TintColor| true))
            .unwrap_or_default(),
    }
}

/// A settings file as read.
#[derive(Debug, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    /// The file held no valid avatar, so the fallback stands in and should be saved.
    pub drawn: bool,
}

/// Reads a settings file. Each missing or invalid field takes its default, and the avatar takes
/// `fallback`, a random alien. None when the text is not a JSON object at all.
pub fn parse(text: &str, fallback: Avatar) -> Option<Loaded> {
    // Some editors start a UTF-8 file with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let d = Settings::default();
    let remember_share = field(&obj, "rememberShare", |_: &bool| true).unwrap_or(d.remember_share);
    let discord_presence =
        field(&obj, "discordPresence", |_: &bool| true).unwrap_or(d.discord_presence);
    // Any option the app does not know, a missing field or a field too many makes the whole
    // avatar invalid, since half an alien chosen by the user is no one's alien.
    let avatar = field(&obj, "avatar", |_: &Avatar| true);
    // The apps list keeps its valid entries, up to the cap, rather than all or nothing.
    let last_apps = match obj.get("lastApps") {
        Some(Value::Array(a)) if remember_share => a
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| text_ok(s))
            .take(MAX_APPS)
            .map(str::to_owned)
            .collect(),
        _ => d.last_apps,
    };
    let accent = field(&obj, "accent", |_: &Accent| true).unwrap_or(d.accent);
    let saved_browser = field(&obj, "youtubeBrowser", |b: &Browser| b.here());
    let avatar_now = avatar.unwrap_or(fallback);
    // A missing or bad look is the avatar's. A valid array reads over it, as a peer's look does.
    // A drawn alien replaces the look too: the app saves the two together, so a look kept beside a
    // random avatar would show one alien in the maker and another to the room.
    let old_look = Look::from_old(avatar_now);
    let look = obj
        .get("look")
        .filter(|_| avatar.is_some())
        .and_then(look_bytes)
        .and_then(|b| Look::parse(&b, old_look))
        .unwrap_or(old_look);
    let mut saved_looks = [None, None, None];
    if let Some(Value::Array(a)) = obj.get("savedLooks") {
        for (slot, v) in saved_looks.iter_mut().zip(a) {
            *slot = saved_look(v);
        }
    }
    // The saucer look reads over its saucer, and only beside one.
    let saucer = field(&obj, "saucer", |_: &Saucer| true);
    let saucer_look = saucer.and_then(|saucer| {
        let bytes = obj.get("saucerLook").and_then(look_bytes)?;
        SaucerLook::parse(&bytes, SaucerLook::from_old(saucer))
    });
    let stage_bars = field(&obj, "stageBars", |_: &BarStyle| true).unwrap_or(d.stage_bars);
    let temperament = read_temperament(&obj, field(&obj, "chatter", |_: &Chatter| true));
    let volume = field(&obj, "volume", |v: &u32| *v <= MAX_VOLUME).unwrap_or(d.volume);
    let discord_join = field(&obj, "discordJoin", |_: &bool| true).unwrap_or(d.discord_join);
    // Older builds never write the marker, and only a tick by hand made their `discordJoin` true.
    let discord_join_set = field(&obj, "discordJoinSet", |_: &bool| true).unwrap_or(discord_join);
    let mut settings = Settings {
        name: field(&obj, "name", |n: &String| name_ok(n.trim()))
            .map(|n| n.trim().to_owned())
            .unwrap_or(d.name),
        output: field(&obj, "output", output_ok).unwrap_or(d.output),
        volume,
        host_mode: field(&obj, "hostMode", |_: &ModeName| true).unwrap_or(d.host_mode),
        turn_sec: field(&obj, "turnSec", |s: &u64| turn_ok(*s)).unwrap_or(d.turn_sec),
        rr_preset: field(&obj, "rrPreset", |_: &RrPreset| true).unwrap_or(d.rr_preset),
        rr_each: field(&obj, "rrEach", |e: &u8| each_ok(*e)).unwrap_or(d.rr_each),
        rr_slot: field(&obj, "rrSlot", |_: &RrSlot| true).unwrap_or(d.rr_slot),
        rr_long_song_min: field(&obj, "rrLongSongMin", |m: &u8| long_song_ok(*m))
            .unwrap_or(d.rr_long_song_min),
        rr_cut: field(&obj, "rrCut", |_: &bool| true).unwrap_or(d.rr_cut),
        remember_share,
        last_apps,
        theme: field(&obj, "theme", |_: &Theme| true).unwrap_or(d.theme),
        accent,
        // Older builds never write this field. A file left on their default, violet, follows the
        // album; one with a color its owner chose keeps it.
        album_accent: field(&obj, "albumAccent", |_: &bool| true)
            .unwrap_or(accent == Accent::Violet),
        background_reacts: field(&obj, "backgroundReacts", |_: &bool| true)
            .unwrap_or(d.background_reacts),
        motion: field(&obj, "motion", |_: &Motion| true).unwrap_or(d.motion),
        text_size: field(&obj, "textSize", |_: &TextSize| true).unwrap_or(d.text_size),
        stage_bars,
        // Older builds never write this field. A file that chose a bar style other than the first
        // keeps the bars it chose; every other file gets the new default.
        stage_visual: field(&obj, "stageVisual", |_: &StageVisual| true).unwrap_or(
            if stage_bars == BarStyle::Bars {
                d.stage_visual
            } else {
                StageVisual::Bars
            },
        ),
        discord_presence,
        discord_join,
        discord_join_set,
        discord_join_members: field(&obj, "discordJoinMembers", |_: &bool| true)
            .unwrap_or(d.discord_join_members),
        member_invites: field(&obj, "memberInvites", |_: &bool| true).unwrap_or(d.member_invites),
        friends_walk_in: field(&obj, "friendsWalkIn", |_: &bool| true).unwrap_or(d.friends_walk_in),
        friends_find_me: field(&obj, "friendsFindMe", |_: &bool| true).unwrap_or(d.friends_find_me),
        update_channel: field(&obj, "updateChannel", |_: &Channel| true)
            .unwrap_or(d.update_channel),
        keep_downloads: field(&obj, "keepDownloads", |_: &bool| true).unwrap_or(d.keep_downloads),
        library_cap_gb: field(&obj, "libraryCapGb", cap_ok).unwrap_or(d.library_cap_gb),
        room_control: field(&obj, "roomControl", |_: &bool| true).unwrap_or(d.room_control),
        discord_share_reminder: field(&obj, "discordShareReminder", |_: &bool| true)
            .unwrap_or(d.discord_share_reminder),
        menu_presence: field(&obj, "menuPresence", |_: &bool| true).unwrap_or(d.menu_presence),
        // Any byte stays as it is: a newer build may offer more lasers, and the app draws one it
        // does not know as the first, so going back and forth never loses the choice.
        laser_type: field(&obj, "laserType", |_: &u8| true).unwrap_or(d.laser_type),
        laser_impact: field(&obj, "laserImpact", |_: &u8| true).unwrap_or(d.laser_impact),
        // 0.4.0 never writes this field. Its file starts the stage at its starting volume, which
        // played the stage there, so a member who turned it down hears no jump after the update.
        stage_level: field(&obj, "stageLevel", |v: &u32| *v <= MAX_VOLUME).unwrap_or(volume),
        avatar: avatar_now,
        look,
        saved_looks,
        chatter: temperament.chatter(),
        temperament,
        bubble_tint: read_tint(&obj),
        bubbles: field(&obj, "bubbles", |_: &bool| true).unwrap_or(d.bubbles),
        stage_mark: field(&obj, "stageMark", |_: &StageMark| true).unwrap_or(d.stage_mark),
        saucer,
        saucer_look,
        others_marks: field(&obj, "othersMarks", |_: &OthersMarks| true).unwrap_or(d.others_marks),
        park_aliens: field(&obj, "parkAliens", |_: &bool| true).unwrap_or(d.park_aliens),
        aliens_off_controls: field(&obj, "aliensOffControls", |_: &bool| true)
            .unwrap_or(d.aliens_off_controls),
        chat_hand_only: field(&obj, "chatHandOnly", |_: &bool| true).unwrap_or(d.chat_hand_only),
        youtube_sign_in: saved_browser.is_some()
            && field(&obj, "youtubeSignIn", |_: &bool| true).unwrap_or(d.youtube_sign_in),
        youtube_browser: saved_browser.unwrap_or(d.youtube_browser),
        hear_with_room: field(&obj, "hearWithRoom", |_: &bool| true).unwrap_or(d.hear_with_room),
        nudge_ms: field(&obj, "nudgeMs", |_: &Nudge| true).unwrap_or(d.nudge_ms),
        buffer: field(&obj, "buffer", |_: &Buffer| true).unwrap_or(d.buffer),
    };
    settings.normalize_join();
    Some(Loaded {
        settings,
        drawn: avatar.is_none(),
    })
}

/// Writes so that a crash or a power loss leaves the old file or the new one. `favorites.rs`
/// saves its file the same way.
pub(crate) fn write<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    crate::files::write_atomic(path, &serde_json::to_vec_pretty(value)?)
}

/// A free name beside `path` for the file it cannot read: `settings.bad-<secs>.json`, with a
/// count after the time if that name is taken, so one backup never replaces another. The stem is
/// the file's own, so `favorites.json` keeps its backups as `favorites.bad-<secs>.json`.
pub(crate) fn backup_path(path: &Path, now_secs: u64) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings".into());
    (1..)
        .map(|n| {
            let tail = if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            };
            path.with_file_name(format!("{stem}.bad-{now_secs}{tail}.json"))
        })
        .find(|p| !p.exists())
        .expect("some count is free")
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The settings in memory, and the file they are saved to.
pub struct SettingsStore {
    /// None when changes cannot be saved: no config folder, or a file that could not be read or
    /// moved aside, which saving would overwrite.
    path: Option<PathBuf>,
    current: Mutex<Settings>,
    /// What went wrong at load, for the UI to say once.
    notice: Mutex<Option<String>>,
}

impl SettingsStore {
    /// Loads `path`. `now_secs` names the backup of a file that cannot be parsed, and `random`
    /// draws the alien of a file that has none.
    pub fn load(path: Option<PathBuf>, now_secs: u64, random: [u8; AVATAR_BYTES]) -> Self {
        let fresh = Settings::fresh(random);
        let (path, Loaded { settings, drawn }, notice) = match path {
            None => (
                None,
                Loaded {
                    settings: fresh,
                    drawn: true,
                },
                Some(
                    "AudioMosh found no folder for its settings, so changes last until it closes."
                        .to_owned(),
                ),
            ),
            Some(path) => match std::fs::read(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                    Some(path),
                    Loaded {
                        settings: fresh,
                        drawn: true,
                    },
                    None,
                ),
                Err(e) => (
                    None,
                    Loaded {
                        settings: fresh,
                        drawn: true,
                    },
                    Some(format!(
                        "AudioMosh could not open its settings file ({e}), so it uses the defaults and keeps changes only until it closes."
                    )),
                ),
                // Bytes that are not UTF-8 are as corrupt as text that is not JSON.
                Ok(bytes) => match String::from_utf8(bytes)
                    .ok()
                    .and_then(|t| parse(&t, fresh.avatar))
                {
                    Some(loaded) => (Some(path), loaded, None),
                    None => {
                        let backup = backup_path(&path, now_secs);
                        match std::fs::rename(&path, &backup) {
                            Ok(()) => (
                                Some(path),
                                Loaded {
                                    settings: fresh,
                                    drawn: true,
                                },
                                Some(format!(
                                    "AudioMosh could not read its settings file, so it uses the defaults. The old file was kept as {}.",
                                    file_name(&backup)
                                )),
                            ),
                            Err(e) => (
                                None,
                                Loaded {
                                    settings: fresh,
                                    drawn: true,
                                },
                                Some(format!(
                                    "AudioMosh could not read its settings file or move it aside ({e}), so it uses the defaults and keeps changes only until it closes."
                                )),
                            ),
                        }
                    }
                },
            },
        };
        if let Some(n) = &notice {
            eprintln!("mosh: {n}");
        }
        // The alien it drew is the user's from now on, so the room sees the same one next time.
        if let (true, Some(path)) = (drawn, &path)
            && let Err(e) = write(path, &settings)
        {
            eprintln!("mosh: AudioMosh could not save your new alien: {e}");
        }
        SettingsStore {
            path,
            current: Mutex::new(settings),
            notice: Mutex::new(notice),
        }
    }

    pub fn get(&self) -> Settings {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Checks and saves `settings`. A failed save changes nothing.
    pub fn set(&self, settings: Settings) -> Res<Settings> {
        let settings = settings.checked()?;
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(path) = &self.path {
            write(path, &settings)
                .map_err(|e| format!("AudioMosh could not save your settings: {e}"))?;
        }
        *current = settings.clone();
        Ok(settings)
    }

    fn take_notice(&self) -> Option<String> {
        self.notice.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// The settings file's name. Older builds read it only under this name.
pub const FILE: &str = "settings.json";

/// Beside the identity key, so two instances that each set `MOSH_IDENTITY` keep their own.
pub fn path(app: &AppHandle) -> Option<PathBuf> {
    crate::files::beside_identity(app.path().app_config_dir(), FILE)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    settings: Settings,
    /// What went wrong when the file loaded, once.
    notice: Option<String>,
}

#[tauri::command]
pub fn get_settings(store: State<'_, SettingsStore>) -> SettingsView {
    SettingsView {
        settings: store.get(),
        notice: store.take_notice(),
    }
}

/// Saves `settings`, gives streams the user has not set the new default volume, shows the room
/// a new avatar, tells the room this window's menu or stops, and shows or hides the Discord
/// presence.
#[tauri::command]
pub async fn set_settings(
    app: AppHandle,
    store: State<'_, SettingsStore>,
    settings: Settings,
) -> Res<Settings> {
    let saved = store.set(settings)?;
    crate::commands::apply_default_gain(&app);
    crate::commands::apply_stage_level(&app);
    crate::commands::apply_network(&app);
    crate::commands::apply_avatar(&app);
    crate::commands::apply_looks(&app);
    crate::commands::apply_room_control(&app);
    crate::lasers::apply_menu_presence(&app);
    crate::presence::sync(&app);
    app.state::<crate::friends_door::FriendsDoor>()
        .set_walk_in(saved.friends_walk_in);
    app.state::<crate::member_invite::MemberInvites>()
        .set(saved.member_invites);
    crate::discord::commands::find_me(&app, saved.friends_find_me);
    Ok(saved)
}

/// Puts every setting back to its default, with a new random alien, as on a first run.
#[tauri::command]
pub async fn reset_settings(app: AppHandle, store: State<'_, SettingsStore>) -> Res<Settings> {
    let saved = store.set(Settings::fresh(rand::random()))?;
    crate::commands::apply_default_gain(&app);
    crate::commands::apply_stage_level(&app);
    crate::commands::apply_network(&app);
    crate::commands::apply_avatar(&app);
    crate::commands::apply_looks(&app);
    crate::commands::apply_room_control(&app);
    crate::lasers::apply_menu_presence(&app);
    crate::presence::sync(&app);
    app.state::<crate::friends_door::FriendsDoor>()
        .set_walk_in(saved.friends_walk_in);
    app.state::<crate::member_invite::MemberInvites>()
        .set(saved.member_invites);
    crate::discord::commands::find_me(&app, saved.friends_find_me);
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::avatar::{Backdrop, Eyes, Skin};
    use mosh_core::saucer::{Dome, Hull, Lights, Paint, Trim};

    /// The random bytes a file with no avatar draws its alien from in these tests.
    const DRAWN: [u8; AVATAR_BYTES] = [1, 2, 3, 4, 5, 6, 7, 8];

    /// [`super::parse`] with the tests' random alien, settings only.
    fn parse(text: &str) -> Option<Settings> {
        super::parse(text, Avatar::random(DRAWN)).map(|l| l.settings)
    }

    fn load(path: Option<PathBuf>, now_secs: u64) -> SettingsStore {
        SettingsStore::load(path, now_secs, DRAWN)
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(test: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("mosh-settings-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    /// A saucer look no #153 saucer is: an orb in a cage, a rim of studs, comets, mixed colors.
    fn a_saucer_look() -> SaucerLook {
        SaucerLook::strict(&[9, 5, 3, 4, 6, 5, 6, 100, 204, 195, 150, 200, 33]).unwrap()
    }

    fn full() -> Settings {
        Settings {
            name: "Ada".into(),
            output: Some("USB headset".into()),
            volume: 80,
            host_mode: ModeName::RoundRobin,
            turn_sec: 90,
            rr_preset: RrPreset::Snake,
            rr_each: 3,
            rr_slot: RrSlot::Time,
            rr_long_song_min: 15,
            rr_cut: true,
            remember_share: true,
            last_apps: vec!["Spotify".into(), "Firefox".into()],
            theme: Theme::Light,
            accent: Accent::Teal,
            album_accent: false,
            background_reacts: false,
            motion: Motion::Reduce,
            text_size: TextSize::Large,
            stage_bars: BarStyle::Wave,
            stage_visual: StageVisual::Moons,
            discord_presence: true,
            discord_join: true,
            discord_join_set: true,
            discord_join_members: false,
            member_invites: false,
            friends_walk_in: false,
            friends_find_me: false,
            avatar: Avatar::random([9, 9, 9, 9, 9, 9, 9, 9]),
            look: Look::strict(&[
                13, 5, 11, 13, 13, 9, 7, 11, 8, 5, 4, 191, 0, 192, 199, 104, 57, 3, 200,
            ])
            .unwrap(),
            saved_looks: [
                Some(SavedLook {
                    name: "Party".into(),
                    look: Look::from_old(Avatar::default()),
                    saucer_look: Some(Some(a_saucer_look())),
                }),
                None,
                Some(SavedLook {
                    name: "Quiet".into(),
                    look: Look::from_old(Avatar::random([2; AVATAR_BYTES])),
                    saucer_look: Some(None),
                }),
            ],
            update_channel: Channel::Dev,
            keep_downloads: true,
            library_cap_gb: Some(5),
            chatter: Chatter::Lively,
            temperament: Temperament {
                chatty: Step::new(4).unwrap(),
                excitable: Step::new(3).unwrap(),
                easy: Step::new(0).unwrap(),
                party: Step::new(1).unwrap(),
                sass: Step::new(4).unwrap(),
            },
            bubble_tint: Tint {
                finish: Finish::Glow,
                color: TintColor::Pink,
            },
            bubbles: false,
            room_control: true,
            discord_share_reminder: false,
            stage_mark: StageMark::PartyHat,
            saucer: Some(Saucer {
                hull: Hull::Ringed,
                paint: Paint::Gold,
                lights: Lights::Rainbow,
                dome: Dome::Open,
                trim: Trim::Stars,
            }),
            saucer_look: Some(a_saucer_look()),
            others_marks: OthersMarks::Ring,
            menu_presence: false,
            laser_type: 3,
            laser_impact: 5,
            stage_level: 150,
            park_aliens: true,
            aliens_off_controls: false,
            chat_hand_only: true,
            youtube_sign_in: true,
            youtube_browser: Browser::Chrome,
            hear_with_room: true,
            nudge_ms: Nudge(-60),
            buffer: Buffer::Smooth,
        }
    }

    #[test]
    fn the_room_hears_the_saved_alien_temperament_tint_and_laser() {
        let saved = full();
        assert_ne!(saved.look, Look::from_old(saved.avatar));
        let sent = saved.looks();
        assert_eq!(
            mosh_core::looks::alien(Some(&sent), saved.avatar),
            saved.look
        );
        assert_eq!(
            sent.saucer_look(&saved.avatar),
            saved.saucer_look.unwrap(),
            "the saucer look rides bytes 25 to 37"
        );
        assert_eq!(sent.saucer(&saved.avatar), saved.saucer.unwrap());
        assert_eq!(sent.temperament(), saved.temperament);
        assert_eq!(sent.tint(), saved.bubble_tint);
        assert_eq!(
            sent.laser(),
            Laser {
                kind: saved.laser_type,
                impact: saved.laser_impact
            }
        );
    }

    #[test]
    fn the_last_stable_release_reads_the_settings_this_build_writes() {
        let d = dir("downgrade");
        let path = d.0.join(FILE);
        write(&path, &full()).unwrap();
        crate::files::downgrade_fixture(FILE, &std::fs::read(&path).unwrap());
    }

    #[test]
    fn the_youtube_sign_in_is_off_with_firefox_until_a_browser_is_picked() {
        let d = Settings::default();
        assert_eq!(
            (d.youtube_sign_in, d.youtube_browser),
            (false, Browser::Firefox)
        );
        assert_eq!(d.sign_in(), None);
        let on = parse(r#"{"youtubeSignIn":true,"youtubeBrowser":"chrome"}"#).unwrap();
        assert_eq!(
            (on.youtube_sign_in, on.youtube_browser),
            (true, Browser::Chrome)
        );
        assert_eq!(on.sign_in(), Some(Browser::Chrome));
        let off = parse(r#"{"youtubeSignIn":false,"youtubeBrowser":"chrome"}"#).unwrap();
        assert_eq!(
            (off.sign_in(), off.youtube_browser),
            (None, Browser::Chrome)
        );
        for bad in [
            r#""netscape""#,
            r#""firefox:/tmp/x""#,
            r#""chrome+kwallet""#,
            "7",
            "null",
            r#""Chrome""#,
        ] {
            let s = parse(&format!(
                r#"{{"youtubeSignIn":true,"youtubeBrowser":{bad}}}"#
            ))
            .unwrap();
            assert_eq!(
                (s.youtube_sign_in, s.youtube_browser),
                (false, Browser::Firefox),
                "{bad}"
            );
        }
        let s = parse(r#"{"youtubeSignIn":true}"#).unwrap();
        assert_eq!(
            (s.youtube_sign_in, s.youtube_browser),
            (false, Browser::Firefox)
        );
        let s = parse(r#"{"youtubeSignIn":"yes","youtubeBrowser":"edge"}"#).unwrap();
        assert_eq!(
            (s.youtube_sign_in, s.youtube_browser),
            (false, Browser::Edge)
        );
    }

    #[test]
    fn a_browser_outside_the_list_is_refused_when_the_ui_saves_it() {
        let mut v = serde_json::to_value(full()).unwrap();
        v["youtubeBrowser"] = "netscape".into();
        assert!(serde_json::from_value::<Settings>(v).is_err());
        let ok = Settings {
            youtube_browser: Browser::Edge,
            ..full()
        };
        assert_eq!(ok.clone().checked().unwrap(), ok);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn safari_is_refused_and_read_as_off_where_yt_dlp_cannot_read_it() {
        let s = Settings {
            youtube_browser: Browser::Safari,
            ..full()
        };
        assert_eq!(
            s.checked().unwrap_err(),
            "Pick a browser yt-dlp can read on this computer."
        );
        let r = parse(r#"{"youtubeSignIn":true,"youtubeBrowser":"safari"}"#).unwrap();
        assert_eq!(
            (r.youtube_sign_in, r.youtube_browser),
            (false, Browser::Firefox)
        );
    }

    #[test]
    fn saving_downloads_is_off_by_default_with_no_limit() {
        let d = Settings::default();
        assert!(!d.keep_downloads);
        assert_eq!(d.library_cap_gb, None);
        for gb in LIBRARY_CAPS_GB {
            let s = parse(&format!(r#"{{"libraryCapGb":{gb}}}"#)).unwrap();
            assert_eq!(s.library_cap_gb, Some(gb));
        }
        for bad in ["3", "0", "-1", "\"5\"", "1.5"] {
            let s = parse(&format!(r#"{{"libraryCapGb":{bad},"keepDownloads":true}}"#)).unwrap();
            assert_eq!((s.library_cap_gb, s.keep_downloads), (None, true), "{bad}");
        }
        assert!(!parse(r#"{"keepDownloads":"yes"}"#).unwrap().keep_downloads);
        assert!(
            Settings {
                library_cap_gb: Some(3),
                ..full()
            }
            .checked()
            .is_err()
        );
    }

    #[test]
    fn a_stage_mark_reads_by_name_and_anything_else_is_the_ring() {
        let d = Settings::default();
        assert_eq!(
            (d.stage_mark, d.others_marks),
            (StageMark::Ring, OthersMarks::Theirs)
        );
        let s = parse(r#"{"stageMark":"partyHat","othersMarks":"ring"}"#).unwrap();
        assert_eq!(
            (s.stage_mark, s.others_marks),
            (StageMark::PartyHat, OthersMarks::Ring)
        );
        // A newer build's mark, a wrong type or a missing field: the defaults, and the avatar and
        // the rest of the file still load.
        let avatar = serde_json::to_string(&full().avatar).unwrap();
        for bad in [r#""fez""#, "3", "null", r#""PartyHat""#] {
            let text = format!(
                r#"{{"stageMark":{bad},"othersMarks":{bad},"avatar":{avatar},"name":"Ada"}}"#
            );
            let loaded = super::parse(&text, Avatar::default()).unwrap();
            assert!(!loaded.drawn, "{bad}");
            assert_eq!(loaded.settings.avatar, full().avatar, "{bad}");
            assert_eq!(loaded.settings.name, "Ada", "{bad}");
            assert_eq!(loaded.settings.stage_mark, StageMark::Ring, "{bad}");
            assert_eq!(loaded.settings.others_marks, OthersMarks::Theirs, "{bad}");
        }
        let missing = parse("{}").unwrap();
        assert_eq!(
            (missing.stage_mark, missing.others_marks),
            (StageMark::Ring, OthersMarks::Theirs)
        );
        let json = serde_json::to_value(full()).unwrap();
        assert_eq!(json["stageMark"], "partyHat");
        assert_eq!(json["othersMarks"], "ring");
    }

    #[test]
    fn a_saucer_reads_as_itself_and_anything_else_is_none() {
        assert_eq!(Settings::default().saucer, None);
        assert_eq!(parse("{}").unwrap().saucer, None);
        let set =
            r#"{"hull":"pod","paint":"cherry","lights":"cyan","dome":"amber","trim":"flames"}"#;
        let want = Saucer {
            hull: Hull::Pod,
            paint: Paint::Cherry,
            lights: Lights::Cyan,
            dome: Dome::Amber,
            trim: Trim::Flames,
        };
        assert_eq!(
            parse(&format!(r#"{{"saucer":{set}}}"#)).unwrap().saucer,
            Some(want)
        );
        // null, a wrong type, a part this build does not know, a missing part: none, and the
        // avatar and the rest of the file still load.
        let avatar = serde_json::to_string(&full().avatar).unwrap();
        let bad_part = set.replace("flames", "lasers");
        let missing = r#"{"hull":"pod"}"#;
        for bad in ["null", "3", r#""pod""#, "[]", &bad_part, missing] {
            let text = format!(r#"{{"saucer":{bad},"avatar":{avatar},"name":"Ada"}}"#);
            let loaded = super::parse(&text, Avatar::default()).unwrap();
            assert!(!loaded.drawn, "{bad}");
            assert_eq!(loaded.settings.saucer, None, "{bad}");
            assert_eq!(loaded.settings.name, "Ada", "{bad}");
        }
        let json = serde_json::to_value(full()).unwrap();
        assert_eq!(
            json["saucer"],
            serde_json::json!({
                "hull": "ringed", "paint": "gold", "lights": "rainbow", "dome": "open",
                "trim": "stars",
            })
        );
        assert_eq!(
            serde_json::to_value(Settings::default()).unwrap()["saucer"],
            Value::Null
        );
    }

    #[test]
    fn room_control_is_off_until_chosen() {
        assert!(!Settings::default().room_control);
        assert!(!parse("{}").unwrap().room_control);
        assert!(!parse(r#"{"roomControl":"yes"}"#).unwrap().room_control);
        assert!(parse(r#"{"roomControl":true}"#).unwrap().room_control);
    }

    #[test]
    fn each_network_field_reads_on_its_own_and_a_bad_one_takes_its_default() {
        let read = |json: &str| {
            let s = parse(json).unwrap();
            (s.hear_with_room, i16::from(s.nudge_ms), s.buffer)
        };
        let default = (false, 0, Buffer::Balanced);
        assert_eq!(read("{}"), default);
        assert_eq!(read(V040), default);
        assert_eq!(
            read(r#"{"hearWithRoom":true,"nudgeMs":250,"buffer":"low"}"#),
            (true, 250, Buffer::Low)
        );
        assert_eq!(
            read(r#"{"hearWithRoom":"yes","nudgeMs":"250","buffer":"smooth"}"#),
            (false, 0, Buffer::Smooth)
        );
        assert_eq!(
            read(r#"{"hearWithRoom":1,"nudgeMs":40,"buffer":"adaptive"}"#),
            (false, 40, Buffer::Balanced)
        );
        assert_eq!(read(r#"{"nudgeMs":null,"buffer":7}"#), default);
    }

    #[test]
    fn a_nudge_off_its_range_or_steps_becomes_the_nearest_one() {
        for (given, want) in [
            ("-100", -100),
            ("400", 400),
            ("-101", -100),
            ("1e300", 400),
            ("-40000", -100),
            ("254", 250),
            ("255", 260),
            ("-14.9", -10),
            ("4", 0),
        ] {
            let file = parse(&format!(r#"{{"nudgeMs":{given}}}"#)).unwrap();
            assert_eq!(i16::from(file.nudge_ms), want, "{given} in a file");
            let sent: Nudge = serde_json::from_str(given).unwrap();
            assert_eq!(i16::from(sent), want, "{given} from the page");
        }
        assert_eq!(serde_json::to_string(&Nudge(-60)).unwrap(), "-60");
    }

    #[test]
    fn your_stage_level_starts_full_and_stays_in_range() {
        assert_eq!(Settings::default().stage_level, 100);
        assert_eq!(Settings::default().stage_gain(), 1.0);
        assert_eq!(parse("{}").unwrap().stage_level, 100);
        assert_eq!(parse(r#"{"stageLevel":35}"#).unwrap().stage_level, 35);
        assert_eq!(parse(r#"{"stageLevel":201}"#).unwrap().stage_level, 100);
        assert_eq!(parse(r#"{"stageLevel":-1}"#).unwrap().stage_level, 100);
        let loud = Settings {
            stage_level: 201,
            ..Settings::default()
        };
        assert!(loud.checked().is_err());
        let ok = Settings {
            stage_level: 200,
            ..Settings::default()
        };
        assert_eq!(ok.checked().unwrap().stage_gain(), 2.0);
    }

    #[test]
    fn a_file_with_no_stage_level_starts_the_stage_at_its_starting_volume() {
        let s = parse(V040).unwrap();
        assert_eq!((s.volume, s.stage_level), (80, 80));
        assert_eq!(parse(r#"{"volume":0}"#).unwrap().stage_level, 0);
        let both = parse(r#"{"volume":40,"stageLevel":150}"#).unwrap();
        assert_eq!(both.stage_level, 150, "a saved level stays");
    }

    #[test]
    fn the_discord_share_reminder_shows_until_closed() {
        assert!(Settings::default().discord_share_reminder);
        assert!(parse("{}").unwrap().discord_share_reminder);
        assert!(
            parse(r#"{"discordShareReminder":"no"}"#)
                .unwrap()
                .discord_share_reminder
        );
        assert!(
            !parse(r#"{"discordShareReminder":false}"#)
                .unwrap()
                .discord_share_reminder
        );
    }

    /// A settings file as 0.4.1-dev.124 wrote it: a `saucer`, no `saucerLook`.
    const DEV124: &str = r#"{"name":"Ada","avatar":{"head":"square","eyes":"four","look":"spiral","mouth":"zigzag","top":"fins","extra":"blush","skin":"silver","backdrop":"sand"},"saucer":{"hull":"pod","paint":"cherry","lights":"cyan","dome":"amber","trim":"flames"}}"#;

    fn dev124_with(extra: &str) -> Settings {
        let mut v: Value = serde_json::from_str(DEV124).unwrap();
        let extra: Value = serde_json::from_str(extra).unwrap();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        parse(&v.to_string()).unwrap()
    }

    #[test]
    fn a_dev_124_file_keeps_its_saucer_and_has_no_saucer_look() {
        let s = parse(DEV124).unwrap();
        let want = Saucer {
            hull: Hull::Pod,
            paint: Paint::Cherry,
            lights: Lights::Cyan,
            dome: Dome::Amber,
            trim: Trim::Flames,
        };
        assert_eq!(s.saucer, Some(want));
        assert_eq!(s.saucer_look, None);
        assert_eq!(
            s.looks().saucer_look(&s.avatar),
            SaucerLook::from_old(want),
            "the room flies the #153 saucer"
        );
    }

    #[test]
    fn a_saucer_look_reads_over_its_saucer_and_only_beside_one() {
        let base = SaucerLook::from_old(parse(DEV124).unwrap().saucer.unwrap());
        let sent = a_saucer_look();
        let text = format!(
            r#"{{"saucerLook":{}}}"#,
            serde_json::to_string(&sent).unwrap()
        );
        assert_eq!(dev124_with(&text).saucer_look, Some(sent));
        // Without a saucer, beside `null` or a bad one: none.
        let avatar = serde_json::to_string(&full().avatar).unwrap();
        for saucer in ["null", "3", r#"{"hull":"pod"}"#] {
            let text = format!(
                r#"{{"avatar":{avatar},"saucer":{saucer},"saucerLook":{}}}"#,
                serde_json::to_string(&sent).unwrap()
            );
            assert_eq!(parse(&text).unwrap().saucer_look, None, "{saucer}");
        }
        let alone = format!(
            r#"{{"avatar":{avatar},"saucerLook":{}}}"#,
            serde_json::to_string(&sent).unwrap()
        );
        assert_eq!(parse(&alone).unwrap().saucer_look, None);
        // A byte that names no option keeps the saucer's part; the rest is read.
        let mut odd = sent.bytes();
        odd[0] = 10;
        odd[7] = 232;
        odd[12] = 255;
        let got = dev124_with(&format!(r#"{{"saucerLook":{}}}"#, serde_json::json!(odd)))
            .saucer_look
            .unwrap();
        let mut want = sent.bytes();
        for i in [0, 7, 12] {
            want[i] = base.bytes()[i];
        }
        assert_eq!(got.bytes(), want);
        // A short array reads what is there, and anything but an array of bytes is none.
        let short = dev124_with(r#"{"saucerLook":[9,5]}"#).saucer_look.unwrap();
        assert_eq!(&short.bytes()[..2], &[9, 5]);
        assert_eq!(&short.bytes()[2..], &base.bytes()[2..]);
        let long = serde_json::to_string(&vec![0; 65]).unwrap();
        for bad in [
            "null",
            "3",
            r#""x""#,
            "{}",
            "[256]",
            "[-1]",
            "[1.5]",
            long.as_str(),
        ] {
            let s = dev124_with(&format!(r#"{{"saucerLook":{bad}}}"#));
            assert_eq!(s.saucer_look, None, "{bad}");
            assert!(s.saucer.is_some(), "{bad}");
        }
    }

    #[test]
    fn the_saucer_look_round_trips_and_is_an_array_of_numbers() {
        let json = serde_json::to_value(full()).unwrap();
        assert_eq!(
            json["saucerLook"],
            serde_json::json!([9, 5, 3, 4, 6, 5, 6, 100, 204, 195, 150, 200, 33])
        );
        assert_eq!(
            serde_json::to_value(Settings::default()).unwrap()["saucerLook"],
            Value::Null
        );
        let back = parse(&json.to_string()).unwrap();
        assert_eq!(back.saucer_look, full().saucer_look);
        assert_eq!(back, full());
        // Serde, as the app's save reads it, is strict.
        let mut bad = json.clone();
        bad["saucerLook"][0] = 10.into();
        assert!(serde_json::from_value::<Settings>(bad).is_err());
        let mut none = json;
        none["saucerLook"] = Value::Null;
        assert_eq!(
            serde_json::from_value::<Settings>(none)
                .unwrap()
                .saucer_look,
            None
        );
        // A save with a look and no saucer keeps no look.
        let mut s = full();
        s.saucer = None;
        assert_eq!(s.checked().unwrap().saucer_look, None);
    }

    #[test]
    fn a_saved_look_keeps_its_saucer_look_or_has_none() {
        let named = |extra: Value| {
            let mut v =
                serde_json::json!({"name": "Party", "look": Look::from_old(Avatar::default())});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            v
        };
        let sent = a_saucer_look();
        let default_base = SaucerLook::from_old(Saucer::from_alien(&Avatar::default()));
        let mut odd = sent.bytes();
        odd[2] = 99;
        let cases = [
            (serde_json::json!({}), None),
            (serde_json::json!({"saucerLook": sent}), Some(Some(sent))),
            (serde_json::json!({"saucerLook": null}), Some(None)),
            (serde_json::json!({"saucerLook": "no"}), None),
            (serde_json::json!({"saucerLook": [256]}), None),
            (serde_json::json!({"saucerLook": vec![0; 65]}), None),
            (
                serde_json::json!({"saucerLook": odd}),
                Some(Some(
                    SaucerLook::parse(&odd, default_base)
                        .filter(|l| l.bytes()[2] == default_base.bytes()[2])
                        .unwrap(),
                )),
            ),
        ];
        for (extra, want) in cases {
            let v = serde_json::json!({"savedLooks": [named(extra.clone())]});
            let s = parse(&v.to_string()).unwrap();
            let saved = s.saved_looks[0].as_ref().expect("the saved look stays");
            assert_eq!(saved.name, "Party", "{extra}");
            assert_eq!(saved.look, Look::from_old(Avatar::default()), "{extra}");
            assert_eq!(saved.saucer_look, want, "{extra}");
        }
        // Every way round-trips through the file, and through what the app sends back.
        let mut sent_back = full();
        sent_back.saved_looks[1] = Some(SavedLook {
            name: "Old".into(),
            look: Look::from_old(Avatar::default()),
            saucer_look: None,
        });
        let text = serde_json::to_string(&sent_back).unwrap();
        assert_eq!(parse(&text).unwrap().saved_looks, sent_back.saved_looks);
        let app: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(app.saved_looks, sent_back.saved_looks);
        let file: Value = serde_json::from_str(&text).unwrap();
        let slots = file["savedLooks"].as_array().unwrap();
        assert_eq!(slots[0]["saucerLook"], serde_json::json!(sent));
        assert!(
            !slots[1].as_object().unwrap().contains_key("saucerLook"),
            "an old slot says nothing"
        );
        assert_eq!(slots[2]["saucerLook"], Value::Null);
    }

    /// A settings file as 0.4.0 wrote it: no `look`, no `savedLooks`.
    const V040: &str = r#"{"name":"Ada","volume":80,"avatar":{"head":"square","eyes":"four","look":"spiral","mouth":"zigzag","top":"fins","extra":"blush","skin":"silver","backdrop":"sand"}}"#;

    fn with(extra: &str) -> Value {
        let mut v: Value = serde_json::from_str(V040).unwrap();
        let extra: Value = serde_json::from_str(extra).unwrap();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    }

    #[test]
    fn a_040_file_loads_unchanged_with_the_look_of_its_avatar() {
        let s = parse(V040).unwrap();
        assert_eq!(s.name, "Ada");
        assert_eq!(s.volume, 80);
        assert_eq!(s.avatar.head, mosh_core::avatar::Head::Square);
        assert_eq!(s.look, Look::from_old(s.avatar));
        assert_eq!(s.saved_looks, [None, None, None]);
        let loaded = super::parse(V040, Avatar::random(DRAWN)).unwrap();
        assert!(!loaded.drawn);
    }

    #[test]
    fn a_bad_look_falls_back_to_the_avatars() {
        let old = parse(V040).unwrap().look;
        let long = vec![0; MAX_LOOK_BYTES + 1];
        let bad = [
            serde_json::json!("x"),
            serde_json::json!({}),
            serde_json::json!(null),
            serde_json::json!([1, "a"]),
            serde_json::json!([1, 256]),
            serde_json::json!([1, -1]),
            serde_json::json!([1.5]),
            serde_json::json!(long),
        ];
        for look in bad {
            let s = parse(&with(&format!(r#"{{"look":{look}}}"#)).to_string()).unwrap();
            assert_eq!(s.look, old, "{look}");
        }
    }

    #[test]
    fn a_valid_look_reads_over_the_avatars_and_a_byte_naming_nothing_keeps_it() {
        let old = parse(V040).unwrap().look.bytes();
        let s = parse(&with(r#"{"look":[13,9]}"#).to_string()).unwrap();
        let mut want = old;
        want[0] = 13;
        assert_eq!(s.look.bytes(), want);
        let s = parse(
            &with(r#"{"look":[13,1,1,0,1,0,0,0,0,0,0,200,200,200,200,200,200,200,200,3,3]}"#)
                .to_string(),
        )
        .unwrap();
        assert_eq!(s.look.bytes()[0], 13);
        assert!(s.look.is_valid());
    }

    #[test]
    fn a_drawn_alien_replaces_the_look_beside_a_damaged_avatar() {
        let mut v = with(r#"{"look":[13,5,11,13,13,9,7,11,8,5,4,191,0,192,199,104,57,3,200]}"#);
        v["avatar"]["extra"] = "wings".into();
        let loaded = super::parse(&v.to_string(), Avatar::random(DRAWN)).unwrap();
        assert!(loaded.drawn);
        assert_eq!(loaded.settings.avatar, Avatar::random(DRAWN));
        assert_eq!(loaded.settings.look, Look::from_old(Avatar::random(DRAWN)));
    }

    #[test]
    fn saved_looks_are_lenient_in_a_file() {
        let good =
            |n: &str| serde_json::json!({"name": n, "look": Look::from_old(Avatar::default())});
        let name25 = "x".repeat(25);
        let entries = serde_json::json!([
            good("  Party  "),
            good(&name25),
            {"name": "Odd", "look": vec![0; 65]},
            good("Fourth"),
        ]);
        let s = parse(&with(&format!(r#"{{"savedLooks":{entries}}}"#)).to_string()).unwrap();
        assert_eq!(s.saved_looks[0].as_ref().unwrap().name, "Party");
        assert_eq!(s.saved_looks[1], None, "a 25 character name");
        assert_eq!(s.saved_looks[2], None, "a look past 64 bytes");

        let more = serde_json::json!([null, null, good("Third"), good("Fourth")]);
        let s = parse(&with(&format!(r#"{{"savedLooks":{more}}}"#)).to_string()).unwrap();
        assert_eq!(s.saved_looks[2].as_ref().unwrap().name, "Third");

        let edge = [
            serde_json::json!({"name": "", "look": [0]}),
            serde_json::json!({"name": "  ", "look": [0]}),
            serde_json::json!({"name": "a\nb", "look": [0]}),
            serde_json::json!({"name": "a\u{202e}b", "look": [0]}),
            serde_json::json!({"name": 5, "look": [0]}),
            serde_json::json!({"name": "Ok"}),
            serde_json::json!({"name": "Ok", "look": "no"}),
            serde_json::json!({"name": "Ok", "look": [256]}),
            serde_json::json!("x"),
            serde_json::json!(null),
        ];
        for e in edge {
            let s = parse(&with(&format!(r#"{{"savedLooks":[{e}]}}"#)).to_string()).unwrap();
            assert_eq!(s.saved_looks, [None, None, None], "{e}");
        }
        for bad in ["null", "\"x\"", "{}", "5"] {
            let s = parse(&with(&format!(r#"{{"savedLooks":{bad}}}"#)).to_string()).unwrap();
            assert_eq!(s.saved_looks, [None, None, None], "{bad}");
        }
        let exact = serde_json::json!({"name": "x".repeat(24), "look": [3]});
        let s = parse(&with(&format!(r#"{{"savedLooks":[{exact}]}}"#)).to_string()).unwrap();
        assert!(s.saved_looks[0].is_some(), "24 characters fit");
    }

    #[test]
    fn the_app_saves_looks_strictly() {
        let mut ok = full();
        ok.saved_looks[0].as_mut().unwrap().name = "  Padded ".into();
        let ok = ok.checked().unwrap();
        assert_eq!(ok.saved_looks[0].as_ref().unwrap().name, "Padded");
        for name in ["", "   ", &"x".repeat(25), "a\nb"] {
            let mut s = full();
            s.saved_looks[2].as_mut().unwrap().name = name.into();
            assert!(s.checked().is_err(), "{name:?}");
        }
        let mut v = serde_json::to_value(full()).unwrap();
        assert!(serde_json::from_value::<Settings>(v.clone()).is_ok());
        let mut cases = vec![serde_json::json!([1, 2, 3]), serde_json::json!(vec![0; 20])];
        let mut bad_byte = serde_json::to_value(full().look).unwrap();
        bad_byte[0] = 14.into();
        cases.push(bad_byte);
        for look in cases {
            v["look"] = look.clone();
            assert!(
                serde_json::from_value::<Settings>(v.clone()).is_err(),
                "{look}"
            );
        }
        v["look"] = serde_json::to_value(full().look).unwrap();
        v["savedLooks"][0]["look"] = serde_json::json!([0]);
        assert!(serde_json::from_value::<Settings>(v.clone()).is_err());
        v["savedLooks"] = serde_json::json!([null, null]);
        assert!(serde_json::from_value::<Settings>(v).is_err());
    }

    #[test]
    fn a_fresh_install_wears_its_alien() {
        let s = Settings::fresh([3; AVATAR_BYTES]);
        assert_eq!(s.look, Look::from_old(s.avatar));
        assert_eq!(Settings::default().look, Look::from_old(Avatar::default()));
    }

    #[test]
    fn the_background_reacts_to_the_music_until_turned_off() {
        assert!(Settings::default().background_reacts);
        assert!(parse("{}").unwrap().background_reacts);
        assert!(
            parse(r#"{"backgroundReacts":"no"}"#)
                .unwrap()
                .background_reacts
        );
        assert!(
            !parse(r#"{"backgroundReacts":false}"#)
                .unwrap()
                .background_reacts
        );
    }

    #[test]
    fn menu_presence_is_on_until_turned_off() {
        assert!(Settings::default().menu_presence);
        assert!(parse("{}").unwrap().menu_presence);
        assert!(parse(r#"{"menuPresence":"no"}"#).unwrap().menu_presence);
        assert!(!parse(r#"{"menuPresence":false}"#).unwrap().menu_presence);
    }

    #[test]
    fn saucer_flight_settings_default_and_read() {
        let d = Settings::default();
        assert!(!d.park_aliens);
        assert!(d.aliens_off_controls);
        let p = parse("{}").unwrap();
        assert!(!p.park_aliens);
        assert!(p.aliens_off_controls);
        let p = parse(r#"{"parkAliens":"yes","aliensOffControls":0}"#).unwrap();
        assert!(!p.park_aliens);
        assert!(p.aliens_off_controls);
        let p = parse(r#"{"parkAliens":true,"aliensOffControls":false}"#).unwrap();
        assert!(p.park_aliens);
        assert!(!p.aliens_off_controls);
    }

    #[test]
    fn chat_hand_only_is_off_until_turned_on() {
        assert!(!Settings::default().chat_hand_only);
        assert!(!parse("{}").unwrap().chat_hand_only);
        assert!(!parse(r#"{"chatHandOnly":"yes"}"#).unwrap().chat_hand_only);
        assert!(parse(r#"{"chatHandOnly":true}"#).unwrap().chat_hand_only);
    }

    #[test]
    fn a_laser_from_a_newer_build_is_kept_and_saved() {
        let d = Settings::default();
        assert_eq!((d.laser_type, d.laser_impact), (0, 0));
        let newer = parse(r#"{"laserType":9,"laserImpact":200}"#).unwrap();
        assert_eq!((newer.laser_type, newer.laser_impact), (9, 200));
        assert!(newer.clone().checked().is_ok());
        for bad in ["256", "-1", "\"3\"", "1.5"] {
            let s = parse(&format!(r#"{{"laserType":{bad},"laserImpact":{bad}}}"#)).unwrap();
            assert_eq!((s.laser_type, s.laser_impact), (0, 0), "{bad}");
        }
    }

    #[test]
    fn a_saved_file_reads_back_the_same() {
        let text = serde_json::to_string(&full()).unwrap();
        assert_eq!(parse(&text), Some(full()));
    }

    #[test]
    fn round_robin_turns_follow_the_song_until_chosen() {
        let d = Settings::default();
        assert_eq!(
            (
                d.rr_preset,
                d.rr_each,
                d.rr_slot,
                d.rr_long_song_min,
                d.rr_cut
            ),
            (RrPreset::InTurn, 1, RrSlot::Song, 10, false)
        );
        let old = parse(r#"{"hostMode":"roundRobin","turnSec":90}"#).unwrap();
        assert_eq!((old.host_mode, old.turn_sec), (ModeName::RoundRobin, 90));
        assert_eq!(
            (old.rr_slot, old.rr_preset, old.rr_each),
            (RrSlot::Song, RrPreset::InTurn, 1)
        );
        let s = parse(
            r#"{"rrPreset":"shuffle","rrEach":9,"rrSlot":"time","rrLongSongMin":30,"rrCut":true}"#,
        )
        .unwrap();
        assert_eq!(
            (
                s.rr_preset,
                s.rr_each,
                s.rr_slot,
                s.rr_long_song_min,
                s.rr_cut
            ),
            (RrPreset::Shuffle, 9, RrSlot::Time, 30, true)
        );
        for bad in [0, 10] {
            let text = format!(r#"{{"rrEach":{bad},"rrPreset":"snake"}}"#);
            let s = parse(&text).unwrap();
            assert_eq!((s.rr_each, s.rr_preset), (1, RrPreset::Snake), "{bad}");
        }
        for ok in LONG_SONG_MINUTES {
            let s = parse(&format!(r#"{{"rrLongSongMin":{ok}}}"#)).unwrap();
            assert_eq!(s.rr_long_song_min, ok);
        }
    }

    #[test]
    fn checked_refuses_turn_settings_out_of_range() {
        for each in [0, 10] {
            assert!(
                Settings {
                    rr_each: each,
                    ..full()
                }
                .checked()
                .is_err()
            );
        }
        assert!(
            Settings {
                rr_long_song_min: 7,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                rr_long_song_min: 30,
                ..full()
            }
            .checked()
            .is_ok()
        );
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        assert_eq!(parse("{}"), Some(Settings::fresh(DRAWN)));
        let s = parse(r#"{"name":"Ada","theme":"dark"}"#).unwrap();
        assert_eq!(s.name, "Ada");
        assert_eq!(s.theme, Theme::Dark);
        assert_eq!(s.volume, 100);
        assert_eq!(s.turn_sec, 60);
        assert_eq!(s.host_mode, ModeName::Open);
    }

    #[test]
    fn aliens_chat_rarely_and_bubbles_show_until_changed() {
        let fresh = Settings::fresh(DRAWN);
        assert_eq!((fresh.chatter, fresh.bubbles), (Chatter::Rare, true));
        let s = parse(r#"{"chatter":"off","bubbles":false}"#).unwrap();
        assert_eq!((s.chatter, s.bubbles), (Chatter::Off, false));
        let s = parse(r#"{"chatter":"lively"}"#).unwrap();
        assert_eq!((s.chatter, s.bubbles), (Chatter::Lively, true));
        let text = serde_json::to_value(full()).unwrap();
        assert_eq!(
            (&text["chatter"], &text["bubbles"]),
            (&"lively".into(), &false.into())
        );
    }

    #[test]
    fn the_temperament_and_tint_read_per_key_and_chatter_follows_chatty() {
        let d = Settings::default();
        assert_eq!(
            (d.temperament, d.bubble_tint),
            (Default::default(), Default::default())
        );
        // A missing or bad trait is the middle, an unknown key is ignored, the rest still load.
        let s = parse(r#"{"temperament":{"excitable":4,"easy":9,"party":"x","mood":1},"bubbleTint":{"finish":"shine","color":"plaid"}}"#).unwrap();
        let t = s.temperament;
        let steps = [t.chatty, t.excitable, t.easy, t.party, t.sass].map(Step::get);
        assert_eq!(steps, [2, 4, 2, 2, 2]);
        assert_eq!(
            s.bubble_tint,
            Tint {
                finish: Finish::Shine,
                color: TintColor::Alien
            }
        );
        for bad in ["null", "5", "\"x\"", "[]"] {
            let s = parse(&format!(r#"{{"temperament":{bad},"bubbleTint":{bad}}}"#)).unwrap();
            assert_eq!(
                (s.temperament, s.bubble_tint),
                (Default::default(), Default::default()),
                "{bad}"
            );
        }
        // An older file has only `chatter`: it sets how chatty the alien is.
        for (c, chatty) in [("off", 0), ("rare", 2), ("lively", 4)] {
            let s = parse(&format!(r#"{{"chatter":"{c}"}}"#)).unwrap();
            assert_eq!(s.temperament.chatty.get(), chatty, "{c}");
        }
        // The two agree: the temperament's own step stays, though more than one step fits a level.
        let s = parse(r#"{"chatter":"rare","temperament":{"chatty":1}}"#).unwrap();
        assert_eq!((s.temperament.chatty.get(), s.chatter), (1, Chatter::Rare));
        let s = parse(r#"{"chatter":"lively","temperament":{"chatty":3}}"#).unwrap();
        assert_eq!(
            (s.temperament.chatty.get(), s.chatter),
            (3, Chatter::Lively)
        );
        // An older build set `chatter` alone: it wins for chatty, and the other traits stay.
        let s = parse(r#"{"chatter":"off","temperament":{"chatty":3,"sass":0}}"#).unwrap();
        assert_eq!(
            (
                s.temperament.chatty.get(),
                s.temperament.sass.get(),
                s.chatter
            ),
            (0, 0, Chatter::Off)
        );
        // `chatter` follows `chatty` on every save.
        let saved = Settings {
            chatter: Chatter::Off,
            ..full()
        }
        .checked()
        .unwrap();
        assert_eq!(saved.chatter, Chatter::Lively);
        let text = serde_json::to_value(&saved).unwrap();
        assert_eq!(text["chatter"], "lively");
        assert_eq!(text["temperament"]["chatty"], 4);
        assert_eq!(
            text["bubbleTint"],
            serde_json::json!({"finish": "glow", "color": "pink"})
        );
    }

    #[test]
    fn letting_discord_friends_ask_is_off_until_turned_on() {
        let fresh = Settings::fresh(DRAWN);
        assert!(!fresh.discord_join && !fresh.discord_join_set);
        let on = parse(r#"{"discordPresence":true,"discordJoin":true}"#).unwrap();
        assert!(on.discord_join);
        let edited =
            parse(r#"{"discordPresence":true,"discordJoin":true,"discordJoinSet":false}"#).unwrap();
        assert!(edited.discord_join_set, "on is always a choice");
        let bad = parse(r#"{"discordJoin":"yes","discordJoinSet":"yes"}"#).unwrap();
        assert!(!bad.discord_join && !bad.discord_join_set);
    }

    #[test]
    fn a_fresh_file_puts_the_join_button_only_on_a_signed_in_profile() {
        let s = Settings {
            discord_presence: true,
            ..Settings::fresh(DRAWN)
        };
        assert!(s.join_button(true));
        assert!(!s.join_button(false));
    }

    #[test]
    fn an_older_file_with_join_off_never_chose() {
        let s = parse(r#"{"discordPresence":true,"discordJoin":false}"#).unwrap();
        assert!(!s.discord_join_set);
        assert!(s.join_button(true));
        assert!(!s.join_button(false));
    }

    #[test]
    fn an_older_file_with_join_on_is_a_choice() {
        let s = parse(r#"{"discordPresence":true,"discordJoin":true}"#).unwrap();
        assert!(s.discord_join_set);
        assert!(s.join_button(true));
        assert!(s.join_button(false));
    }

    #[test]
    fn a_chosen_off_stays_off_through_presence_off_and_on() {
        let off =
            parse(r#"{"discordPresence":true,"discordJoin":false,"discordJoinSet":true}"#).unwrap();
        assert!(!off.join_button(true));
        let away = Settings {
            discord_presence: false,
            ..off
        }
        .checked()
        .unwrap();
        let back = Settings {
            discord_presence: true,
            ..away
        }
        .checked()
        .unwrap();
        assert!(back.discord_join_set);
        assert!(!back.join_button(true));
    }

    #[test]
    fn turning_presence_off_turns_a_chosen_on_back_into_never_chose() {
        let off = Settings {
            discord_presence: false,
            ..full()
        }
        .checked()
        .unwrap();
        assert!(!off.discord_join && !off.discord_join_set, "saved off");
        // A file an older build saved with presence off and ask on.
        let old = parse(r#"{"discordPresence":false,"discordJoin":true}"#).unwrap();
        assert!(!old.discord_join && !old.discord_join_set);
        // Presence back on: a signed-out host needs to tick the box again.
        let back = Settings {
            discord_presence: true,
            ..old
        }
        .checked()
        .unwrap();
        assert!(!back.join_button(false));
        assert!(back.join_button(true));
    }

    #[test]
    fn with_presence_off_there_is_never_a_join_button() {
        for (discord_join, discord_join_set) in [(false, false), (false, true), (true, true)] {
            let s = Settings {
                discord_presence: false,
                discord_join,
                discord_join_set,
                ..full()
            };
            assert!(!s.join_button(true) && !s.join_button(false));
        }
    }

    #[test]
    fn members_get_the_join_code_from_a_signed_in_host_with_join_on() {
        let at = |json: &str, signed_in| parse(json).unwrap().join_members(signed_in);
        let presence = r#"{"discordPresence":true}"#;
        assert!(at(presence, true), "on in a file without it");
        assert!(!at(presence, false), "signed out");
        let ticked = r#"{"discordPresence":true,"discordJoin":true}"#;
        assert!(at(ticked, true));
        assert!(!at(ticked, false), "a signed-out tick covers its own alone");
        let join_off = r#"{"discordPresence":true,"discordJoin":false,"discordJoinSet":true}"#;
        assert!(!at(join_off, true));
        assert!(!at(r#"{"discordPresence":false}"#, true));
        let unticked = r#"{"discordPresence":true,"discordJoinMembers":false}"#;
        assert!(!at(unticked, true));
        assert!(parse(unticked).unwrap().join_button(true), "its own stays");
        assert!(Settings::fresh(DRAWN).discord_join_members);
    }

    #[test]
    fn the_update_channel_is_stable_until_dev_builds_are_turned_on() {
        assert_eq!(Settings::default().update_channel, Channel::Stable);
        assert_eq!(parse("{}").unwrap().update_channel, Channel::Stable);
        let dev = parse(r#"{"updateChannel":"dev"}"#).unwrap();
        assert_eq!(dev.update_channel, Channel::Dev);
        for bad in [r#""Dev""#, r#""prod""#, "true", "null"] {
            let s = parse(&format!(r#"{{"updateChannel":{bad}}}"#)).unwrap();
            assert_eq!(s.update_channel, Channel::Stable, "{bad}");
        }
        // It is saved under its own name, beside the other fields.
        let json: Value = serde_json::to_value(full()).unwrap();
        assert_eq!(json["updateChannel"], "dev");
    }

    #[test]
    fn the_update_channel_survives_a_save_and_a_load() {
        let d = dir("channel");
        let path = d.0.join("settings.json");
        let store = load(Some(path.clone()), 1);
        let saved = store
            .set(Settings {
                update_channel: Channel::Dev,
                ..Settings::default()
            })
            .unwrap();
        assert_eq!(saved.update_channel, Channel::Dev);
        let again = load(Some(path.clone()), 2);
        assert_eq!(again.get().update_channel, Channel::Dev);
        // The UI must send it: the command's object has every field.
        let mut ui = serde_json::to_value(Settings::default()).unwrap();
        ui.as_object_mut().unwrap().remove("updateChannel");
        assert!(serde_json::from_value::<Settings>(ui).is_err());
        again.set(Settings::default()).unwrap();
        assert_eq!(load(Some(path), 3).get().update_channel, Channel::Stable);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let s = parse(r#"{"name":"Ada","discord":true,"future":{"x":1}}"#).unwrap();
        assert_eq!(s.name, "Ada");
    }

    #[test]
    fn each_invalid_field_falls_back_alone() {
        let bad = r#"{
            "name": "this name is far longer than thirty-two characters",
            "output": "",
            "volume": 201,
            "hostMode": "chaos",
            "turnSec": 9,
            "rememberShare": "yes",
            "theme": "sepia",
            "accent": 7,
            "albumAccent": "yes",
            "motion": null,
            "textSize": "huge",
            "stageBars": "confetti",
            "stageVisual": "confetti",
            "discordPresence": "on",
            "discordJoin": 1,
            "discordJoinMembers": "no",
            "memberInvites": "no",
            "friendsWalkIn": "no",
            "friendsFindMe": "no",
            "updateChannel": "nightly",
            "keepDownloads": null,
            "libraryCapGb": 4,
            "chatter": "chatty",
            "bubbles": "no",
            "rrPreset": "zigzag",
            "rrEach": 10,
            "rrSlot": "minute",
            "rrLongSongMin": 7,
            "rrCut": "yes"
        }"#;
        let mut s = parse(bad).unwrap();
        // rememberShare fell back to true, so lastApps is read, and it is missing.
        assert_eq!(s, Settings::fresh(DRAWN));
        s = parse(r#"{"volume": -5, "turnSec": 3601, "accent": "teal"}"#).unwrap();
        assert_eq!((s.volume, s.turn_sec, s.accent), (100, 60, Accent::Teal));
        s = parse(r#"{"volume": 50.5, "turnSec": 10}"#).unwrap();
        assert_eq!((s.volume, s.turn_sec), (100, 10));
        s = parse(r#"{"volume": 0, "turnSec": 3600}"#).unwrap();
        assert_eq!((s.volume, s.turn_sec), (0, 3600));
    }

    #[test]
    fn album_art_is_on_for_new_files_and_files_left_on_violet() {
        let fresh = Settings::fresh(DRAWN);
        assert_eq!((fresh.album_accent, fresh.accent), (true, Accent::Violet));
        // Every file an older build wrote lacks the field: violet, its default, follows the album,
        // and a color its owner chose stays.
        let s = parse(r#"{"accent":"violet"}"#).unwrap();
        assert_eq!((s.album_accent, s.accent), (true, Accent::Violet));
        let s = parse(r#"{"accent":"rose"}"#).unwrap();
        assert_eq!((s.album_accent, s.accent), (false, Accent::Rose));
        // A saved choice wins, and keeps the color an older build shows.
        let s = parse(r#"{"albumAccent":true,"accent":"rose"}"#).unwrap();
        assert_eq!((s.album_accent, s.accent), (true, Accent::Rose));
        let s = parse(r#"{"albumAccent":false,"accent":"violet"}"#).unwrap();
        assert_eq!((s.album_accent, s.accent), (false, Accent::Violet));
        // A wrong type falls back alone, the way a missing field does.
        let s = parse(r#"{"albumAccent":"yes","accent":"rose","volume":50}"#).unwrap();
        assert_eq!(
            (s.album_accent, s.accent, s.volume),
            (false, Accent::Rose, 50)
        );
        assert!(parse(r#"{"albumAccent":1}"#).unwrap().album_accent);
    }

    #[test]
    fn members_friends_can_ask_to_join_unless_the_file_says_no() {
        assert!(Settings::fresh(DRAWN).member_invites);
        // Every file an older build wrote lacks the field.
        assert!(parse(r#"{"volume":50}"#).unwrap().member_invites);
        assert!(!parse(r#"{"memberInvites":false}"#).unwrap().member_invites);
    }

    #[test]
    fn friends_can_walk_in_unless_the_file_says_no() {
        assert!(Settings::fresh(DRAWN).friends_walk_in);
        // Every file an older build wrote lacks the field.
        assert!(parse(r#"{"volume":50}"#).unwrap().friends_walk_in);
        assert!(!parse(r#"{"friendsWalkIn":false}"#).unwrap().friends_walk_in);
    }

    #[test]
    fn this_device_is_listed_for_friends_unless_the_file_says_no() {
        assert!(Settings::fresh(DRAWN).friends_find_me);
        // Every file an older build wrote lacks the field.
        assert!(parse(r#"{"volume":50}"#).unwrap().friends_find_me);
        assert!(!parse(r#"{"friendsFindMe":false}"#).unwrap().friends_find_me);
    }

    #[test]
    fn each_bar_style_loads_by_name_and_a_bad_one_takes_the_default_alone() {
        assert_eq!(Settings::fresh(DRAWN).stage_bars, BarStyle::Bars);
        for (name, style) in [
            ("bars", BarStyle::Bars),
            ("mirror", BarStyle::Mirror),
            ("peaks", BarStyle::Peaks),
            ("wave", BarStyle::Wave),
        ] {
            let text = format!(r#"{{"stageBars":"{name}","accent":"rose"}}"#);
            let s = parse(&text).unwrap();
            assert_eq!((s.stage_bars, s.accent), (style, Accent::Rose), "{name}");
        }
        let s = parse(r#"{"stageBars":"Wave ","accent":"rose","volume":50}"#).unwrap();
        assert_eq!(
            (s.stage_bars, s.accent, s.volume),
            (BarStyle::Bars, Accent::Rose, 50)
        );
        assert_eq!(
            parse(r#"{"stageBars":4}"#).unwrap().stage_bars,
            BarStyle::Bars
        );
    }

    #[test]
    fn each_stage_visual_loads_by_name_and_a_bad_one_takes_the_default_alone() {
        assert_eq!(
            Settings::fresh(DRAWN).stage_visual,
            StageVisual::HaloRibbons
        );
        for (name, visual) in [
            ("bars", StageVisual::Bars),
            ("ribbons", StageVisual::Ribbons),
            ("halo", StageVisual::Halo),
            ("moons", StageVisual::Moons),
            ("sparks", StageVisual::Sparks),
            ("aurora", StageVisual::Aurora),
            ("river", StageVisual::River),
            ("haloRibbons", StageVisual::HaloRibbons),
        ] {
            let text = format!(r#"{{"stageVisual":"{name}","stageBars":"peaks","accent":"rose"}}"#);
            let s = parse(&text).unwrap();
            assert_eq!(
                (s.stage_visual, s.stage_bars, s.accent),
                (visual, BarStyle::Peaks, Accent::Rose),
                "{name}"
            );
            let saved = serde_json::to_value(&s).unwrap();
            assert_eq!(
                saved["stageVisual"], name,
                "{name} is saved under its own name"
            );
        }
        // A name that is not one of the eight falls back alone, by the rule for a missing field.
        let s = parse(r#"{"stageVisual":"Halo","accent":"rose","volume":50}"#).unwrap();
        assert_eq!(
            (s.stage_visual, s.accent, s.volume),
            (StageVisual::HaloRibbons, Accent::Rose, 50)
        );
        assert_eq!(
            parse(r#"{"stageVisual":4,"stageBars":"wave"}"#)
                .unwrap()
                .stage_visual,
            StageVisual::Bars
        );
    }

    #[test]
    fn a_file_from_an_older_build_keeps_the_bar_style_its_owner_chose() {
        // Older builds never write `stageVisual`. Mirror, Peaks and Wave were choices, so they stay.
        for style in ["mirror", "peaks", "wave"] {
            let s = parse(&format!(r#"{{"stageBars":"{style}"}}"#)).unwrap();
            assert_eq!(s.stage_visual, StageVisual::Bars, "{style}");
        }
        // Bars is also what a member who never chose has, so the new default takes it.
        for text in [
            "{}",
            r#"{"stageBars":"bars"}"#,
            r#"{"stageBars":"confetti"}"#,
        ] {
            assert_eq!(
                parse(text).unwrap().stage_visual,
                StageVisual::HaloRibbons,
                "{text}"
            );
        }
        // A saved choice wins over the rule, whichever bar style sits beside it.
        let s = parse(r#"{"stageVisual":"halo","stageBars":"wave"}"#).unwrap();
        assert_eq!(
            (s.stage_visual, s.stage_bars),
            (StageVisual::Halo, BarStyle::Wave)
        );
        let s = parse(r#"{"stageVisual":"bars","stageBars":"bars"}"#).unwrap();
        assert_eq!(s.stage_visual, StageVisual::Bars);
    }

    #[test]
    fn names_follow_the_room_rules() {
        assert_eq!(parse(r#"{"name":"  Ada  "}"#).unwrap().name, "Ada");
        assert_eq!(
            parse(&format!(r#"{{"name":"{}"}}"#, "x".repeat(32)))
                .unwrap()
                .name
                .len(),
            32
        );
        assert_eq!(
            parse(&format!(r#"{{"name":"{}"}}"#, "x".repeat(33)))
                .unwrap()
                .name,
            ""
        );
        assert_eq!(parse(r#"{"name":"bad\u0007bell"}"#).unwrap().name, "");
        assert_eq!(parse(r#"{"name":"evil\u202Eflip"}"#).unwrap().name, "");
        assert_eq!(parse(r#"{"name":12}"#).unwrap().name, "");
    }

    #[test]
    fn the_apps_list_keeps_its_valid_entries() {
        let many: Vec<String> = (0..80).map(|i| format!("\"app{i}\"")).collect();
        let s = parse(&format!(r#"{{"lastApps":[{}]}}"#, many.join(","))).unwrap();
        assert_eq!(s.last_apps.len(), MAX_APPS);
        let s = parse(r#"{"lastApps":["Spotify", "", 3, "tab\u0009name", "Firefox"]}"#).unwrap();
        assert_eq!(s.last_apps, ["Spotify", "Firefox"]);
        let s = parse(r#"{"rememberShare":false,"lastApps":["Spotify"]}"#).unwrap();
        assert!(s.last_apps.is_empty());
        assert!(
            parse(r#"{"lastApps":"Spotify"}"#)
                .unwrap()
                .last_apps
                .is_empty()
        );
    }

    #[test]
    fn text_that_is_not_an_object_is_corrupt() {
        for text in [
            "",
            "not json",
            "[]",
            "null",
            "42",
            r#"{"name":"Ada""#,
            "\u{feff}",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        assert_eq!(parse("\u{feff}{}"), Some(Settings::fresh(DRAWN)));
    }

    #[test]
    fn checked_refuses_bad_values_and_trims_the_name() {
        assert_eq!(full().checked(), Ok(full()));
        let ok = Settings {
            name: "  Ada ".into(),
            ..full()
        }
        .checked()
        .unwrap();
        assert_eq!(ok.name, "Ada");
        assert!(
            Settings {
                name: "a\u{202E}b".into(),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                name: "x".repeat(33),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                output: Some(String::new()),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                output: Some("x".repeat(MAX_TEXT + 1)),
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                volume: 201,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                turn_sec: 9,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                turn_sec: 3601,
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                last_apps: vec!["a\nb".into()],
                ..full()
            }
            .checked()
            .is_err()
        );
        assert!(
            Settings {
                last_apps: vec!["a".into(); MAX_APPS + 1],
                ..full()
            }
            .checked()
            .is_err()
        );
        let off = Settings {
            remember_share: false,
            ..full()
        }
        .checked()
        .unwrap();
        assert!(off.last_apps.is_empty());
    }

    #[test]
    fn a_missing_file_loads_defaults_and_keeps_its_random_alien() {
        let d = dir("missing");
        let path = d.0.join("settings.json");
        let store = load(Some(path.clone()), 1);
        assert_eq!(store.get(), Settings::fresh(DRAWN));
        assert_eq!(store.take_notice(), None);
        // Written at once, for the alien it drew.
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()),
            Some(Settings::fresh(DRAWN))
        );
        store.set(full()).unwrap();
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()),
            Some(full())
        );
        assert_eq!(load(Some(path), 2).get(), full());
    }

    #[test]
    fn a_corrupt_file_is_kept_aside_and_reported_once() {
        let d = dir("corrupt");
        let path = d.0.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        let store = load(Some(path.clone()), 1700000000);
        assert_eq!(store.get(), Settings::fresh(DRAWN));
        let backup = d.0.join("settings.bad-1700000000.json");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{ not json");
        // The new file holds the defaults and the alien drawn for them.
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()),
            Some(Settings::fresh(DRAWN))
        );
        let notice = store.take_notice().unwrap();
        assert!(notice.contains("settings.bad-1700000000.json"), "{notice}");
        assert!(
            !notice.contains(&*d.0.to_string_lossy()),
            "no full path: {notice}"
        );
        assert_eq!(store.take_notice(), None);
        // Saving writes a new file and leaves the backup alone.
        store.set(full()).unwrap();
        assert_eq!(load(Some(path), 1700000001).get(), full());
        assert!(backup.exists());
    }

    #[test]
    fn a_file_that_is_not_utf8_is_kept_aside_too() {
        let d = dir("bytes");
        let path = d.0.join("settings.json");
        std::fs::write(&path, [0xff, 0xfe, b'{', 0x80]).unwrap();
        let store = load(Some(path.clone()), 9);
        assert_eq!(store.get(), Settings::fresh(DRAWN));
        assert!(store.take_notice().unwrap().contains("settings.bad-9.json"));
        assert_eq!(
            std::fs::read(d.0.join("settings.bad-9.json")).unwrap(),
            [0xff, 0xfe, b'{', 0x80]
        );
        // The path stays, so changes are saved again.
        store.set(full()).unwrap();
        assert_eq!(load(Some(path), 10).get(), full());
    }

    #[test]
    fn a_save_leaves_no_temporary_file() {
        let d = dir("tmp");
        let path = d.0.join("settings.json");
        load(Some(path.clone()), 1).set(full()).unwrap();
        let names: Vec<_> = std::fs::read_dir(&d.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn a_second_corrupt_file_never_replaces_the_first_backup() {
        let d = dir("twice");
        let path = d.0.join("settings.json");
        std::fs::write(&path, "first").unwrap();
        load(Some(path.clone()), 1);
        std::fs::write(&path, "second").unwrap();
        load(Some(path.clone()), 2);
        // Within the same second, the third backup takes a count.
        std::fs::write(&path, "third").unwrap();
        let store = load(Some(path.clone()), 2);
        assert!(
            store
                .take_notice()
                .unwrap()
                .contains("settings.bad-2-2.json")
        );
        for (name, text) in [
            ("settings.bad-1.json", "first"),
            ("settings.bad-2.json", "second"),
            ("settings.bad-2-2.json", "third"),
        ] {
            assert_eq!(std::fs::read_to_string(d.0.join(name)).unwrap(), text);
        }
    }

    #[test]
    fn an_identity_override_names_its_backup_after_its_own_file() {
        let d = dir("identity");
        let path = d.0.join("alt.settings.json");
        std::fs::write(&path, "[]").unwrap();
        load(Some(path), 5);
        assert_eq!(
            std::fs::read_to_string(d.0.join("alt.settings.bad-5.json")).unwrap(),
            "[]"
        );
    }

    #[test]
    fn a_refused_save_changes_nothing() {
        let d = dir("refused");
        let path = d.0.join("settings.json");
        let store = load(Some(path.clone()), 1);
        store.set(full()).unwrap();
        assert!(
            store
                .set(Settings {
                    volume: 999,
                    ..full()
                })
                .is_err()
        );
        assert_eq!(store.get(), full());
        assert_eq!(load(Some(path), 2).get(), full());
    }

    #[test]
    fn without_a_folder_settings_live_in_memory() {
        let store = load(None, 1);
        assert!(store.take_notice().is_some());
        assert_eq!(store.set(full()).unwrap(), full());
        assert_eq!(store.get(), full());
    }

    #[test]
    fn the_avatar_saves_and_loads_by_option_name() {
        let text = serde_json::to_string(&full()).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["avatar"]["skin"], "tangerine", "{text}");
        let loaded = super::parse(&text, Avatar::random(DRAWN)).unwrap();
        assert_eq!(loaded.settings.avatar, full().avatar);
        assert!(!loaded.drawn);
    }

    #[test]
    fn a_damaged_avatar_falls_back_to_a_random_alien_and_nothing_else_does() {
        let good = serde_json::to_value(full().avatar).unwrap();
        let mut cases = Vec::new();
        for (key, bad) in [
            ("skin", Value::from("plaid")),
            ("eyes", Value::from(2)),
            ("head", Value::Null),
            ("backdrop", Value::from("")),
        ] {
            let mut a = good.clone();
            a[key] = bad;
            cases.push(a);
        }
        let mut short = good.clone();
        short.as_object_mut().unwrap().remove("mouth");
        cases.push(short);
        let mut long = good.clone();
        long["hat"] = "fez".into();
        cases.push(long);
        cases.extend([
            Value::from("https://example.com/alien.png"),
            Value::from("/home/ada/alien.svg"),
            serde_json::json!([4, 1, 1, 0, 1, 0, 0, 0]),
            Value::Null,
        ]);
        for avatar in cases {
            let file = serde_json::json!({ "name": "Ada", "volume": 80, "avatar": avatar });
            let loaded = super::parse(&file.to_string(), Avatar::random(DRAWN)).unwrap();
            assert_eq!(loaded.settings.avatar, Avatar::random(DRAWN), "{avatar}");
            assert!(loaded.drawn, "{avatar}");
            assert_eq!(
                (loaded.settings.name.as_str(), loaded.settings.volume),
                ("Ada", 80)
            );
        }
    }

    #[test]
    fn a_file_from_before_avatars_gets_one_saved_and_keeps_its_fields() {
        let d = dir("upgrade");
        let path = d.0.join("settings.json");
        std::fs::write(&path, r#"{"name":"Ada","theme":"dark"}"#).unwrap();
        let store = load(Some(path.clone()), 1);
        let got = store.get();
        assert_eq!((got.name.as_str(), got.theme), ("Ada", Theme::Dark));
        assert_eq!(got.avatar, Avatar::random(DRAWN));
        assert_eq!(store.take_notice(), None);
        // The next start, with other random bytes, keeps the same alien.
        let again = SettingsStore::load(Some(path), 2, [200; AVATAR_BYTES]).get();
        assert_eq!(again, got);
    }

    #[test]
    fn a_chosen_avatar_survives_a_restart_and_a_reset_draws_a_new_one() {
        let d = dir("chosen");
        let path = d.0.join("settings.json");
        let store = load(Some(path.clone()), 1);
        let mine = Avatar {
            eyes: Eyes::Four,
            skin: Skin::Coral,
            backdrop: Backdrop::Nebula,
            ..Avatar::default()
        };
        store
            .set(Settings {
                avatar: mine,
                ..store.get()
            })
            .unwrap();
        assert_eq!(
            SettingsStore::load(Some(path.clone()), 2, [77; AVATAR_BYTES])
                .get()
                .avatar,
            mine
        );
        let reset = store.set(Settings::fresh([3; AVATAR_BYTES])).unwrap();
        assert_eq!(reset.avatar, Avatar::random([3; AVATAR_BYTES]));
        assert_eq!(load(Some(path), 3).get().avatar, reset.avatar);
    }

    #[test]
    fn the_default_volume_is_a_gain() {
        assert_eq!(Settings::fresh(DRAWN).gain(), 1.0);
        assert_eq!(
            Settings {
                volume: 50,
                ..full()
            }
            .gain(),
            0.5
        );
        assert_eq!(
            Settings {
                volume: MAX_VOLUME,
                ..full()
            }
            .gain(),
            2.0
        );
    }
}
