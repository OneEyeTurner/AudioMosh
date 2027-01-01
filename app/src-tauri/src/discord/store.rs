//! The account's state and everything that changes it.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mosh_core::directory::MAX_ANSWERED;
use mosh_core::discord::{
    AccessToken, Account, PassRefusal, Profile, RefreshToken, Tokens, friends_due, pass_due,
    pass_in_date, retry_after_ms, token_due, wait_over,
};
use mosh_core::friends::{FriendId, Friends};
use mosh_core::ids::PeerId;
use mosh_core::pass::{DiscordId, Pass};
use mosh_engine::discord::{
    ApiError, Config, DirectoryError, Discord, Relationships, SignInError, SignedIn as Granted,
};
use mosh_engine::discord_picture::PictureKey;
use mosh_engine::{SecretKey, load_or_create_identity};
use tauri::async_runtime::{spawn, spawn_blocking};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::view::{DiscordAccount, notice};
use super::{Files, Pictures};

/// The least time between two renewals that worked, whatever life the servers give.
const RENEWAL_GAP_MS: u64 = 60 * 60 * 1000;
/// How long sign-out waits for each removal from the friend directory.
const LEAVE_WAIT: Duration = Duration::from_secs(3);

pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// When something may next be tried.
#[derive(Debug, Clone, Copy, Default)]
struct Retry {
    after_ms: u64,
    failures: u32,
}

impl Retry {
    fn ready(&self, now_ms: u64) -> bool {
        wait_over(self.after_ms, now_ms)
    }

    fn worked(&mut self, now_ms: u64) {
        self.failures = 0;
        self.after_ms = now_ms.saturating_add(RENEWAL_GAP_MS);
    }

    fn failed(&mut self, now_ms: u64) {
        self.failures = self.failures.saturating_add(1);
        self.after_ms = now_ms.saturating_add(retry_after_ms(self.failures));
    }
}

/// What this run has told the friend directory for a signed-in account.
#[derive(Debug, Default)]
struct Listing {
    /// When a check-in was last sent. The switch does not reset it. None: due at once.
    checked_ms: Option<u64>,
    /// When a removal was last sent since the switch moved. None: due at once.
    removal_ms: Option<u64>,
    /// The upkeep has nothing to try again: what the switch asks for has worked since it last
    /// moved, or a retry cannot help.
    settled: bool,
    /// The last check-in was refused for this computer's clock.
    clock_wrong: bool,
}

/// A signed-in account and what is known about it beyond its file.
struct SignedIn {
    account: Account,
    /// Whether Discord gives this sign-in the friends list, read yet or not.
    friends_listed: bool,
    /// Discord has given the list, or said it withholds it, since the start or the sign-in. A
    /// check-in before that has no list to keep its answer for.
    friends_answered: bool,
    /// Why the last ask for a pass gave none.
    pass_refused: Option<PassRefusal>,
    /// The profile picture as a `data:` URL, fetched after each start.
    picture: Option<String>,
    token: Retry,
    pass: Retry,
    picture_fetch: Retry,
    /// When the name, the picture and the friends list were last read.
    read_at_ms: Option<u64>,
    listing: Listing,
}

impl SignedIn {
    fn new(account: Account, friends_listed: bool, read_at_ms: Option<u64>) -> Box<Self> {
        Box::new(Self {
            account,
            friends_listed,
            friends_answered: false,
            pass_refused: None,
            picture: None,
            token: Retry::default(),
            pass: Retry::default(),
            picture_fetch: Retry::default(),
            read_at_ms,
            listing: Listing::default(),
        })
    }

    /// An account read back from its file. The scope says whether there is a list until a read
    /// says otherwise.
    fn loaded(account: Account) -> Box<Self> {
        let listed = account.tokens.scopes.relationships;
        Self::new(account, listed, None)
    }

    /// Takes the answer to an ask for a pass. The caller saves the account.
    fn got_pass(&mut self, got: Result<Pass, PassRefusal>, now_ms: u64) {
        match got {
            Ok(pass) => {
                self.account.pass = Some(pass);
                self.pass_refused = None;
                self.pass.worked(now_ms);
            }
            Err(why) => {
                self.pass_refused = Some(why);
                self.pass.failed(now_ms);
            }
        }
    }

    fn got_picture(&mut self, got: Result<String, ApiError>, now_ms: u64) {
        match got {
            Ok(picture) => self.picture = Some(picture),
            Err(_) => self.picture_fetch.failed(now_ms),
        }
    }
}

enum State {
    SignedOut,
    SigningIn {
        /// Dropping the sender gives the sign-in up.
        _cancel: oneshot::Sender<()>,
        /// The account Discord is being asked about again, set aside until that sign-in ends.
        /// It comes back unless the sign-in works.
        before: Option<Box<SignedIn>>,
    },
    SignedIn(Box<SignedIn>),
}

impl State {
    /// The account held, signed in or set aside.
    fn held(&self) -> Option<&SignedIn> {
        match self {
            Self::SignedIn(signed_in) => Some(signed_in),
            Self::SigningIn { before, .. } => before.as_deref(),
            Self::SignedOut => None,
        }
    }

    fn held_mut(&mut self) -> Option<&mut SignedIn> {
        match self {
            Self::SignedIn(signed_in) => Some(signed_in),
            Self::SigningIn { before, .. } => before.as_deref_mut(),
            Self::SignedOut => None,
        }
    }

    /// Takes the account held and leaves signed out, which gives up a sign-in that waits.
    fn take(&mut self) -> Option<Box<SignedIn>> {
        match std::mem::replace(self, Self::SignedOut) {
            Self::SignedIn(signed_in) => Some(signed_in),
            Self::SigningIn { before, .. } => before,
            Self::SignedOut => None,
        }
    }

    /// Ends a sign-in that gave nothing: the account set aside comes back.
    fn give_up(&mut self) {
        if matches!(self, Self::SigningIn { .. }) {
            *self = self.take().map_or(Self::SignedOut, Self::SignedIn);
        }
    }
}

struct Inner {
    state: State,
    /// The cached Discord friends. Empty when signed out.
    friends: Friends,
    /// Grows at every sign-in, cancel and sign-out.
    epoch: u64,
    /// What the page was last given.
    shown: DiscordAccount,
}

impl Inner {
    fn view(&self, now_ms: u64) -> DiscordAccount {
        match &self.state {
            State::SignedOut => DiscordAccount::SignedOut,
            State::SigningIn { .. } => DiscordAccount::SigningIn,
            State::SignedIn(s) => {
                let pass = pass_in_date(s.account.pass.as_ref(), now_ms);
                DiscordAccount::SignedIn {
                    name: s.account.profile.name.clone(),
                    handle: s.account.profile.handle.clone(),
                    picture: s.picture.clone(),
                    friends: s.friends_listed.then(|| self.friends.len()),
                    pass,
                    notice: {
                        let refused = s.pass_refused.filter(|_| !pass);
                        let clock = s.listing.clock_wrong.then_some(PassRefusal::ClockWrong);
                        refused.or(clock).map(notice)
                    },
                }
            }
        }
    }
}

/// What a sign-in got: from Discord, the answer to the ask for a pass, the picture, and when.
type Outcome = (
    Granted,
    Result<Pass, PassRefusal>,
    Option<Result<String, ApiError>>,
    u64,
);

/// How the page hears of the account: the `discord-account` event.
type Tell = Box<dyn Fn(&DiscordAccount) + Send + Sync>;

/// The app's one Discord account, kept in Tauri's state.
pub struct DiscordStore {
    /// None when this computer cannot set up TLS.
    client: Option<Arc<Discord>>,
    files: Files,
    pictures: Pictures,
    /// The device key, which signs the ask for a pass and what the friend directory is told.
    identity: Option<PathBuf>,
    /// The setting "List this device for Discord friends".
    find_me: AtomicBool,
    inner: Mutex<Inner>,
    /// One upkeep at a time, so a refresh token is never spent twice and a removal from the
    /// friend directory never passes a check-in on its way.
    work: tokio::sync::Mutex<()>,
    emit: Tell,
}

impl DiscordStore {
    pub fn load(
        config: Config,
        files: Files,
        pictures: Pictures,
        identity: Option<PathBuf>,
        find_me: bool,
        emit: impl Fn(&DiscordAccount) + Send + Sync + 'static,
    ) -> Self {
        let (state, friends) = match files.load() {
            Some((account, friends)) => (State::SignedIn(SignedIn::loaded(account)), friends),
            None => (State::SignedOut, Friends::default()),
        };
        Self {
            client: Discord::new(config).ok().map(Arc::new),
            files,
            pictures,
            identity,
            find_me: AtomicBool::new(find_me),
            inner: Mutex::new(Inner {
                state,
                friends,
                epoch: 0,
                shown: DiscordAccount::SignedOut,
            }),
            work: tokio::sync::Mutex::default(),
            emit: Box::new(emit),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The account for a command to hand the page.
    pub fn show(&self, now_ms: u64) -> DiscordAccount {
        let mut inner = self.lock();
        inner.shown = inner.view(now_ms);
        inner.shown.clone()
    }

    /// Tells the page the account as it is now. A page that was reloaded holds no promise, so
    /// this is how it hears that a sign-in ended.
    fn tell(&self) {
        let account = self.show(unix_ms());
        (self.emit)(&account);
    }

    /// Tells the page of the account, if it changed since the page was last given it.
    pub fn tell_changes(&self, now_ms: u64) {
        let account = {
            let mut inner = self.lock();
            let account = inner.view(now_ms);
            if account == inner.shown {
                return;
            }
            inner.shown = account.clone();
            account
        };
        (self.emit)(&account);
    }

    /// Whether an account is held. A pass that lapses does not sign it out.
    pub fn signed_in(&self) -> bool {
        self.lock().state.held().is_some()
    }

    /// The pass held, in date or not. None when signed out or none was had.
    pub fn pass(&self) -> Option<Pass> {
        self.lock().state.held()?.account.pass
    }

    /// The Discord friends. None when signed out or while Discord withholds the list.
    pub fn friends(&self) -> Option<Friends> {
        let inner = self.lock();
        let held = inner.state.held().filter(|s| s.friends_listed);
        held.map(|_| inner.friends.clone())
    }

    /// Remembers that the friend `discord` was in a room this app hosts, on `device`, and saves
    /// the list. Gives their name when the host has not had that device in a room before, heard
    /// over the friend link or not, and None otherwise or where [`Self::friends`] is None.
    pub fn note_device(&self, discord: DiscordId, device: PeerId) -> Option<String> {
        let mut inner = self.lock();
        inner.state.held().filter(|s| s.friends_listed)?;
        if !inner.friends.note_device(discord, device) {
            return None;
        }
        self.files.save_friends(&inner.friends);
        inner.friends.get(discord).map(|friend| friend.name.clone())
    }

    /// Remembers that the friend `discord` asked over the friend link from `device`, and saves
    /// the list. It vouches for nothing: [`Self::note_device`] still names the friend the first
    /// time that device is in a room.
    pub fn note_heard(&self, discord: DiscordId, device: PeerId) {
        let mut inner = self.lock();
        let listed = inner.state.held().is_some_and(|s| s.friends_listed);
        if listed && inner.friends.note_heard(discord, device) {
            self.files.save_friends(&inner.friends);
        }
    }

    /// Shows no more invites from `friend`, or shows them again, and saves the list.
    pub fn mute_invites(&self, friend: FriendId, muted: bool) {
        let mut inner = self.lock();
        let listed = inner.state.held().is_some_and(|s| s.friends_listed);
        if listed && inner.friends.mute_invites(friend, muted) {
            self.files.save_friends(&inner.friends);
        }
    }

    /// What a call to a server needs of the signed-in account, with the epoch it was read in.
    fn read<T>(&self, read: impl FnOnce(&SignedIn) -> Option<T>) -> Option<(u64, T)> {
        let inner = self.lock();
        let State::SignedIn(signed_in) = &inner.state else {
            return None;
        };
        Some((inner.epoch, read(signed_in)?))
    }

    /// Applies an answer, unless something signed in or out since `epoch`.
    fn apply(&self, epoch: u64, change: impl FnOnce(&mut SignedIn, &mut Friends)) -> bool {
        let mut inner = self.lock();
        let Inner {
            state,
            friends,
            epoch: now,
            ..
        } = &mut *inner;
        match state {
            State::SignedIn(signed_in) if *now == epoch => {
                change(signed_in, friends);
                true
            }
            _ => false,
        }
    }

    /// Opens Discord's page with `open_browser` and returns once the sign-in ends, with the
    /// account settled and saved. It reads as signing in until then. Signed in with a friends
    /// list, it returns the account and does nothing. Signed in without one, it asks Discord
    /// again, and the account stays as it is unless that works. An error is a sentence for the
    /// user.
    pub async fn sign_in(
        &self,
        open_browser: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<DiscordAccount, String> {
        let client = self
            .client
            .as_ref()
            .ok_or("AudioMosh could not set up a secure connection on this computer.")?;
        let (epoch, pictures, mut cancelled) = {
            let mut inner = self.lock();
            match &inner.state {
                State::SigningIn { .. } => {
                    return Err("A Discord sign-in is already waiting in your browser.".into());
                }
                State::SignedIn(signed_in) if signed_in.friends_listed => {
                    drop(inner);
                    return Ok(self.show(unix_ms()));
                }
                State::SignedOut | State::SignedIn(_) => {}
            }
            let (cancel, cancelled) = oneshot::channel();
            let before = inner.state.take();
            inner.state = State::SigningIn {
                _cancel: cancel,
                before,
            };
            inner.epoch += 1;
            (inner.epoch, self.pictures.epoch(), cancelled)
        };
        // Kept outside the flow, so that tokens of a sign-in given up half way are revoked.
        let mut issued = None;
        let mut user = None;
        let outcome = {
            let flow = async {
                let granted = client.sign_in(open_browser, &mut issued).await?;
                user = Some(granted.profile.id);
                let now_ms = unix_ms();
                let (pass, picture) = tokio::join!(
                    self.ask_pass(&granted.tokens.access, now_ms),
                    self.picture_of(&granted.profile, pictures),
                );
                Ok((granted, pass, picture, now_ms))
            };
            tokio::select! {
                biased;
                _ = &mut cancelled => Err(SignInError::Cancelled),
                outcome = flow => outcome,
            }
        };
        let settled = self.settle(epoch, outcome);
        self.tell();
        match settled {
            Ok(replaced) => {
                if let Some(before) = replaced {
                    let user = before.account.profile.id;
                    self.discard(&before.account.tokens, Some(user)).await;
                }
                {
                    let _work = self.work.lock().await;
                    self.keep_listed(unix_ms()).await;
                }
                Ok(self.show(unix_ms()))
            }
            Err(why) => {
                // The page gets a sentence. The cause, which holds no link or token, is logged.
                if !matches!(why, SignInError::Cancelled) {
                    eprintln!("discord: sign-in failed: {why:?}");
                }
                if let Some(tokens) = issued {
                    self.discard(&tokens, user).await;
                }
                Err(why.to_string())
            }
        }
    }

    /// Asks Discord to forget tokens that nothing here holds. Revoking one takes every token
    /// Discord gave this app for its user, so those of the user held here, or of an unknown one
    /// who may be that user, are left to run out.
    async fn discard(&self, tokens: &Tokens, user: Option<FriendId>) {
        let may_be_held = self
            .lock()
            .state
            .held()
            .is_some_and(|held| user.is_none_or(|user| user == held.account.profile.id));
        if !may_be_held && let Some(client) = &self.client {
            client.revoke(tokens).await;
        }
    }

    /// Ends the sign-in of `epoch`. One that worked is signed in and saved, and gives back the
    /// account it replaces. One that did not leaves things as they were. One given up meanwhile
    /// is settled already.
    fn settle(
        &self,
        epoch: u64,
        outcome: Result<Outcome, SignInError>,
    ) -> Result<Option<Box<SignedIn>>, SignInError> {
        let mut inner = self.lock();
        if inner.epoch != epoch {
            return Err(SignInError::Cancelled);
        }
        let (granted, pass, picture, now_ms) = match outcome {
            Ok(outcome) => outcome,
            Err(why) => {
                inner.state.give_up();
                return Err(why);
            }
        };
        let before = inner.state.take();
        let same = before
            .as_ref()
            .filter(|before| before.account.profile.id == granted.profile.id);
        let account = Account {
            tokens: granted.tokens,
            profile: granted.profile,
            // The same person on the same device: a pass in hand stays good if no new one came.
            pass: same.and_then(|before| before.account.pass),
        };
        // What was cached for another account, or left by a sign-in that no longer reads, is not
        // this one's.
        if same.is_none() {
            inner.friends = Friends::default();
            self.files.delete_friends();
        }
        let listed = granted.relationships != Relationships::Withheld;
        // A list that was not read is due at once.
        let read = matches!(granted.relationships, Relationships::Listed(_));
        let mut signed_in = SignedIn::new(account, listed, read.then_some(now_ms));
        signed_in.friends_answered = granted.relationships != Relationships::Failed;
        signed_in.got_pass(pass, now_ms);
        if let Some(picture) = picture {
            signed_in.got_picture(picture, now_ms);
        }
        self.files.save_account(&signed_in.account);
        match granted.relationships {
            Relationships::Listed(list) => {
                inner.friends = inner.friends.refreshed(list, now_ms);
                self.files.save_friends(&inner.friends);
            }
            Relationships::Withheld => {
                inner.friends = Friends::default();
                self.files.delete_friends();
            }
            // What is cached stays.
            Relationships::Failed => {}
        }
        inner.state = State::SignedIn(signed_in);
        Ok(before)
    }

    /// Gives up the sign-in that waits, if one does. The account reads at once as it did before.
    pub fn cancel_sign_in(&self) {
        let signed_out = {
            let mut inner = self.lock();
            if !matches!(inner.state, State::SigningIn { .. }) {
                return;
            }
            inner.state.give_up();
            inner.epoch += 1;
            matches!(inner.state, State::SignedOut)
        };
        // A picture the sign-in was loading is not kept. An account that came back keeps its own.
        if signed_out {
            self.pictures.forget();
        }
        self.tell();
    }

    /// Signs out: both files go and the page hears of it, whatever happens. Then the account
    /// leaves the friend directory if it can, and Discord is asked to forget the tokens.
    pub async fn sign_out(&self) -> DiscordAccount {
        let left = self.forget(None);
        self.tell();
        if let Some(account) = left {
            // First: a token Discord has revoked removes nothing.
            self.leave_directory(&account.tokens.access).await;
            // The same user may have signed in again meanwhile, or be signing in: a revoke takes
            // every token Discord gave this app for the user, a waiting sign-in's too.
            let signing_in = matches!(self.lock().state, State::SigningIn { .. });
            if !signing_in {
                self.discard(&account.tokens, Some(account.profile.id))
                    .await;
            }
        }
        self.show(unix_ms())
    }

    /// Takes every device of the account out of the friend directory, or this one alone where
    /// that fails. Best effort: an entry that stays runs out within 8 days.
    async fn leave_directory(&self, token: &AccessToken) {
        let Some(client) = &self.client else { return };
        let Some(key) = self.device_key().await else {
            return;
        };
        let all = client.remove_account(token, &key, unix_ms());
        if matches!(timeout(LEAVE_WAIT, all).await, Ok(Ok(()))) {
            return;
        }
        // A sign-in since then may have filed this device again, and this would take it out.
        if !matches!(self.lock().state, State::SignedOut) {
            return;
        }
        let one = client.remove_device(&key, unix_ms());
        if !matches!(timeout(LEAVE_WAIT, one).await, Ok(Ok(()))) {
            eprintln!("discord: the friend directory did not remove this device");
        }
    }

    /// Sends one removal of this device, which needs no token, and does not wait for it. For a
    /// sign-out that Discord forced.
    async fn remove_in_background(&self, now_ms: u64) {
        let (Some(client), Some(key)) = (self.client.clone(), self.device_key().await) else {
            return;
        };
        spawn(async move {
            if client.remove_device(&key, now_ms).await.is_err() {
                eprintln!("discord: the friend directory did not remove this device");
            }
        });
    }

    /// Signs out on this computer and gives back the account there was. With `epoch`, only if
    /// nothing signed in or out since.
    fn forget(&self, epoch: Option<u64>) -> Option<Account> {
        let account = {
            let mut inner = self.lock();
            if epoch.is_some_and(|epoch| epoch != inner.epoch) {
                return None;
            }
            inner.epoch += 1;
            inner.friends = Friends::default();
            self.files.delete_account();
            self.files.delete_friends();
            inner.state.take().map(|signed_in| signed_in.account)
        };
        // Not under the account's lock: this deletes a file for each cached picture.
        self.pictures.forget();
        account
    }

    /// Does whatever is due at `now_ms`: a new token, a new pass, the picture.
    pub async fn upkeep(&self, now_ms: u64) {
        let _work = self.work.lock().await;
        self.keep_token(now_ms).await;
        self.keep_pass(now_ms).await;
        self.keep_picture(now_ms).await;
        // A check-in or a removal not sent yet, or one that failed.
        let owed = |s: &SignedIn| (!s.listing.settled).then_some(());
        if self.read(owed).is_some() {
            self.keep_listed(now_ms).await;
        }
    }

    /// The lobby opened: reads the name, the picture and the friends list again, at most once
    /// in five minutes.
    pub async fn refresh(&self, now_ms: u64) -> DiscordAccount {
        {
            let _work = self.work.lock().await;
            self.keep_token(now_ms).await;
            let due = self.read(|s| friends_due(s.read_at_ms, now_ms).then_some(()));
            if let Some((epoch, ())) = due
                && self.apply(epoch, |s, _| s.read_at_ms = Some(now_ms))
            {
                self.read_account(now_ms).await;
            }
            self.keep_pass(now_ms).await;
            self.keep_picture(now_ms).await;
            self.keep_listed(now_ms).await;
        }
        self.show(now_ms)
    }

    /// Takes the setting "List this device for Discord friends", at once: no check-in starts
    /// after an off. True when that changed it, and [`Self::apply_find_me`] then tells the
    /// friend directory.
    pub fn set_find_me(&self, on: bool) -> bool {
        self.find_me.swap(on, SeqCst) != on
    }

    /// Tells the friend directory what the setting says now. Off removes at once. On checks in at
    /// once only when the last check-in is five minutes old or there was none. A check-in on its
    /// way ends first, so no removal is followed by it.
    pub async fn apply_find_me(&self, now_ms: u64) {
        let _work = self.work.lock().await;
        if let Some(s) = self.lock().state.held_mut() {
            s.listing = Listing {
                checked_ms: s.listing.checked_ms,
                ..Listing::default()
            };
        }
        self.keep_listed(now_ms).await;
    }

    /// Tells the friend directory what the setting says, at most once in five minutes. On, with a
    /// pass in date and the friends list answered, it checks in and keeps the devices listed for
    /// each friend. Off, it removes this device, until that has worked once. Only under
    /// [`Self::work`].
    async fn keep_listed(&self, now_ms: u64) {
        let on = self.find_me.load(SeqCst);
        let due = |s: &SignedIn| {
            let (wanted, sent_ms) = match on {
                true => (
                    s.friends_answered && pass_in_date(s.account.pass.as_ref(), now_ms),
                    s.listing.checked_ms,
                ),
                false => (!s.listing.settled, s.listing.removal_ms),
            };
            (wanted && friends_due(sent_ms, now_ms)).then(|| s.account.tokens.access.clone())
        };
        let Some((epoch, token)) = self.read(due) else {
            return;
        };
        self.apply(epoch, |s, _| match on {
            true => s.listing.checked_ms = Some(now_ms),
            false => s.listing.removal_ms = Some(now_ms),
        });
        let (Some(client), Some(key)) = (&self.client, self.device_key().await) else {
            return;
        };
        if on {
            self.check_in(client, epoch, token, &key, now_ms).await;
        } else if client.remove_device(&key, now_ms).await.is_ok() {
            self.apply(epoch, |s, _| s.listing.settled = true);
        }
    }

    /// One check-in, and what its answer says of each friend's listed devices, saved. A failed
    /// one keeps what there was.
    async fn check_in(
        &self,
        client: &Discord,
        mut epoch: u64,
        token: AccessToken,
        key: &SecretKey,
        now_ms: u64,
    ) {
        let mut got = client.check_in(&token, key, now_ms).await;
        // A refused token, as everywhere: a renewal tells whether Discord still takes it.
        if got == Err(DirectoryError::SignInAgain) && self.renew_token(now_ms).await {
            let access = |s: &SignedIn| Some(s.account.tokens.access.clone());
            let Some((renewed, token)) = self.read(access) else {
                return;
            };
            epoch = renewed;
            got = client.check_in(&token, key, now_ms).await;
        }
        self.apply(epoch, |s, friends| {
            s.listing.clock_wrong = got == Err(DirectoryError::ClockWrong);
            // A token still refused after a renewal waits for the lobby, not for the upkeep.
            s.listing.settled = matches!(got, Ok(_) | Err(DirectoryError::SignInAgain));
            match got {
                Ok(answer) => {
                    if take_listed(friends, answer.friends) {
                        self.files.save_friends(friends);
                    }
                }
                Err(why) => eprintln!("discord: the friend directory check-in failed ({why:?})"),
            }
        });
    }

    async fn keep_token(&self, now_ms: u64) {
        let due = |s: &SignedIn| token_due(s.account.tokens.expires_at_ms, now_ms).then_some(());
        if self.read(due).is_some() {
            self.renew_token(now_ms).await;
        }
    }

    /// Trades the refresh token for new tokens, unless the last try says to wait. One that
    /// Discord no longer takes signs out. True when the account holds new tokens. Only under
    /// [`Self::work`].
    async fn renew_token(&self, now_ms: u64) -> bool {
        let Some(client) = &self.client else {
            return false;
        };
        let spend = |s: &SignedIn| {
            let ready = s.token.ready(now_ms);
            ready.then(|| (s.account.tokens.refresh.clone(), s.account.profile.id))
        };
        let Some((epoch, (refresh, user))) = self.read(spend) else {
            return false;
        };
        match client.refresh(&refresh, now_ms).await {
            Ok(tokens) => {
                if self.keep_tokens(&refresh, &tokens, now_ms) {
                    return true;
                }
                // Signed out or in again while Discord answered, so these are nobody's.
                self.discard(&tokens, Some(user)).await;
            }
            Err(ApiError::InvalidGrant) => {
                if self.adopt(epoch, &refresh) {
                    return true;
                }
                if self.forget(Some(epoch)).is_some() {
                    self.remove_in_background(now_ms).await;
                }
            }
            Err(_) => {
                self.apply(epoch, |s, _| s.token.failed(now_ms));
            }
        }
        false
    }

    /// Gives the account that holds `spent` the tokens bought with it, and saves them. A
    /// refresh token works once, so this holds for an account set aside too. False when no
    /// account here holds `spent` any more.
    fn keep_tokens(&self, spent: &RefreshToken, tokens: &Tokens, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let holder = inner.state.held_mut();
        let Some(s) = holder.filter(|s| s.account.tokens.refresh == *spent) else {
            return false;
        };
        s.friends_listed &= tokens.scopes.relationships;
        s.account.tokens = tokens.clone();
        s.token.worked(now_ms);
        self.files.save_account(&s.account);
        true
    }

    /// Two instances of the app may share the files, and a refresh token works once. When the
    /// other one used `spent` and saved what it got, this one takes that account for its own.
    /// False when `discord.json` holds nothing newer than `spent`.
    fn adopt(&self, epoch: u64, spent: &RefreshToken) -> bool {
        let mut inner = self.lock();
        if inner.epoch != epoch {
            return false;
        }
        let saved = self.files.load();
        let Some((account, friends)) = saved.filter(|(a, _)| a.tokens.refresh != *spent) else {
            return false;
        };
        inner.state = State::SignedIn(SignedIn::loaded(account));
        inner.friends = friends;
        inner.epoch += 1;
        true
    }

    async fn ask_pass(&self, token: &AccessToken, now_ms: u64) -> Result<Pass, PassRefusal> {
        let client = self.client.as_ref().ok_or(PassRefusal::Local)?;
        let key = self.device_key().await.ok_or(PassRefusal::Local)?;
        client.request_pass(token, &key, now_ms).await
    }

    /// This device's key. None, with a line in the log, when it does not load.
    async fn device_key(&self) -> Option<SecretKey> {
        let path = self.identity.clone()?;
        let loaded = spawn_blocking(move || load_or_create_identity(&path)).await;
        loaded
            .ok()?
            .map_err(|e| {
                // The kind alone: the whole error names a path. A file that is no key holds no
                // I/O error.
                let io = e.downcast_ref::<std::io::Error>();
                let kind = io.map_or(ErrorKind::InvalidData, std::io::Error::kind);
                eprintln!("discord: the device key did not load ({kind:?})");
            })
            .ok()
    }

    /// Asks for a pass when there is none, or the one held is in its last day.
    async fn keep_pass(&self, now_ms: u64) {
        let access = |s: &SignedIn| Some(s.account.tokens.access.clone());
        let due = |s: &SignedIn| {
            (pass_due(s.account.pass.as_ref(), now_ms) && s.pass.ready(now_ms))
                .then(|| s.account.tokens.access.clone())
        };
        let Some((mut epoch, token)) = self.read(due) else {
            return;
        };
        let mut got = self.ask_pass(&token, now_ms).await;
        // The service would not take the token: Discord may have withdrawn it.
        if got == Err(PassRefusal::SignInAgain) && self.renew_token(now_ms).await {
            let Some((renewed, token)) = self.read(access) else {
                return;
            };
            epoch = renewed;
            got = self.ask_pass(&token, now_ms).await;
        }
        self.apply(epoch, |s, _| {
            s.got_pass(got, now_ms);
            if got.is_ok() {
                self.files.save_account(&s.account);
            }
        });
    }

    /// The profile picture as a `data:` URL. None when the profile has none. `pictures` is
    /// [`Pictures::epoch`] as it was when the profile was read, under the account's lock.
    async fn picture_of(
        &self,
        profile: &Profile,
        pictures: u64,
    ) -> Option<Result<String, ApiError>> {
        let avatar = profile.avatar.as_ref()?;
        let key = PictureKey::new(profile.id, avatar.clone());
        let client = self.client.as_ref()?;
        Some(self.pictures.load(client, &key, pictures).await)
    }

    /// A friend's picture as a `data:` URL, for a view that shows friends. The caller names the
    /// friend by their id on the list, and the hash is the one Discord's own list gave, so
    /// nothing a peer sends chooses what is fetched. None for someone who is not on the list,
    /// has no picture, or whose picture did not load.
    pub async fn friend_picture(&self, friend: FriendId) -> Option<String> {
        let (key, epoch) = {
            let inner = self.lock();
            let friend = inner.friends.iter().find(|f| f.id == friend)?;
            let key = PictureKey::new(friend.id, friend.avatar.clone()?);
            (key, self.pictures.epoch())
        };
        let client = self.client.as_ref()?;
        self.pictures.load(client, &key, epoch).await.ok()
    }

    async fn keep_picture(&self, now_ms: u64) {
        let due = |s: &SignedIn| {
            (s.picture.is_none() && s.picture_fetch.ready(now_ms))
                .then(|| (s.account.profile.clone(), self.pictures.epoch()))
        };
        let Some((epoch, (profile, pictures))) = self.read(due) else {
            return;
        };
        if let Some(got) = self.picture_of(&profile, pictures).await {
            self.apply(epoch, |s, _| s.got_picture(got, now_ms));
        }
    }

    /// Reads the profile and the friends list. Only under [`Self::work`].
    async fn read_account(&self, now_ms: u64) {
        let Some(client) = &self.client else { return };
        let tokens = |s: &SignedIn| Some(s.account.tokens.clone());
        let Some((mut epoch, mut held)) = self.read(tokens) else {
            return;
        };
        let mut profile = client.profile(&held.access).await;
        // Withdrawn, or run out. A refresh tells which.
        if matches!(profile, Err(ApiError::Unauthorized)) && self.renew_token(now_ms).await {
            let Some(renewed) = self.read(tokens) else {
                return;
            };
            (epoch, held) = renewed;
            profile = client.profile(&held.access).await;
        }
        // A token Discord will not take says nothing, about the friends list least of all.
        if matches!(profile, Err(ApiError::Unauthorized)) {
            return;
        }
        let friends = client.friends_list(&held).await;
        self.apply(epoch, |s, kept| {
            if let Ok(profile) = profile {
                if profile.avatar != s.account.profile.avatar {
                    s.picture = None;
                    s.picture_fetch = Retry::default();
                }
                s.account.profile = profile;
                self.files.save_account(&s.account);
            }
            match friends {
                Relationships::Listed(list) => {
                    *kept = kept.refreshed(list, now_ms);
                    s.friends_listed = true;
                    s.friends_answered = true;
                    self.files.save_friends(kept);
                }
                // Discord withholds the list. The cache stays for when it gives it again.
                Relationships::Withheld => {
                    s.friends_listed = false;
                    s.friends_answered = true;
                }
                // Out of reach: what was known still holds.
                Relationships::Failed => {}
            }
        });
    }
}

/// [`Friends::set_listed`] for the friend directory's `answer`. The service cuts an answer at
/// [`MAX_ANSWERED`] devices, so a full one says nothing of the friends it leaves out, and theirs
/// stay. True when any friend's list changed.
fn take_listed(friends: &mut Friends, mut answer: Vec<(FriendId, Vec<PeerId>)>) -> bool {
    if answer.iter().map(|(_, keys)| keys.len()).sum::<usize>() >= MAX_ANSWERED {
        // Of two entries for one id the first stands, so an answered friend's own comes first.
        let kept: Vec<_> = friends
            .iter()
            .map(|f| (f.id, f.listed().to_vec()))
            .collect();
        answer.extend(kept);
    }
    friends.set_listed(&answer)
}
