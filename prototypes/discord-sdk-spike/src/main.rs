//! Spike: can Rust load Discord's Social SDK, sign in, and read the friends list?
//! Prints each step. Prints no token.
#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code)]
mod sdk {
    include!(concat!(env!("OUT_DIR"), "/sdk.rs"));
}
use sdk::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const APP_ID: u64 = 1579251998383939636;
static DONE: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
/// Friends' status can arrive after the client is ready, so the report waits this long.
const SETTLE: Duration = Duration::from_secs(5);

/// A borrowed view of a Rust string, valid for the call it is passed to.
fn s(v: &str) -> Discord_String {
    Discord_String { ptr: v.as_ptr() as *mut u8, size: v.len() }
}
/// Copies a string the SDK returned or lent.
unsafe fn text(v: Discord_String) -> String {
    if v.ptr.is_null() {
        return String::new();
    }
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(v.ptr, v.size) }).into_owned()
}
/// Copies a string the SDK returned through an out parameter, then frees it.
unsafe fn take(f: impl FnOnce(*mut Discord_String)) -> String {
    let mut v = Discord_String { ptr: std::ptr::null_mut(), size: 0 };
    f(&mut v);
    let out = unsafe { text(Discord_String { ptr: v.ptr, size: v.size }) };
    unsafe { Discord_Free(v.ptr as *mut c_void) };
    out
}
unsafe fn failed(step: &str, r: *mut Discord_ClientResult) -> bool {
    if unsafe { Discord_ClientResult_Successful(r) } {
        return false;
    }
    let why = unsafe { take(|o| Discord_ClientResult_Error(r, o)) };
    println!("FAIL {step}: {why}");
    DONE.store(true, Ordering::SeqCst);
    true
}

struct Ctx {
    client: *mut Discord_Client,
    verifier: String,
}

unsafe extern "C" fn on_log(msg: Discord_String, sev: Discord_LoggingSeverity, _: *mut c_void) {
    if std::env::var_os("SPIKE_LOG").is_some() {
        println!("  sdk[{sev}] {}", unsafe { text(msg) }.trim_end());
    }
}

unsafe extern "C" fn on_status(st: Discord_Client_Status, err: Discord_Client_Error, detail: i32, _: *mut c_void) {
    let name = unsafe { take(|o| Discord_Client_StatusToString(st, o)) };
    println!("status: {name} (error {err}, detail {detail})");
    if st != Discord_Client_Status_Ready {
        return;
    }
    READY.store(true, Ordering::SeqCst);
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

/// Discord's `StatusType`, by its documented number, so a renamed constant cannot break the build.
fn status_word(status: i64) -> &'static str {
    match status {
        0 => "online",
        1 => "offline",
        2 => "blocked",
        3 => "idle",
        4 => "dnd",
        5 => "invisible",
        6 => "streaming",
        _ => "unknown",
    }
}

/// Reads who signed in, the friends and their status. Reads only: it calls no SDK function that
/// changes a friend, an invite or the user's own activity.
unsafe fn report(client: *mut Discord_Client) {
    unsafe {
        let mut me = Discord_UserHandle { opaque: std::ptr::null_mut() };
        if Discord_Client_GetCurrentUserV2(client, &mut me) {
            if flag("--names") {
                println!("signed in as {}", take(|o| Discord_UserHandle_DisplayName(&mut me, o)));
            } else {
                println!("signed in");
            }
            Discord_UserHandle_Drop(&mut me);
        }
        let mut rel = Discord_RelationshipHandleSpan { ptr: std::ptr::null_mut(), size: 0 };
        Discord_Client_GetRelationships(client, &mut rel);
        let (mut friends, mut online, mut here) = (0, 0, 0);
        for i in 0..rel.size {
            let r = rel.ptr.add(i);
            if Discord_RelationshipHandle_DiscordRelationshipType(r) != Discord_RelationshipType_Friend {
                continue;
            }
            friends += 1;
            let mut u = Discord_UserHandle { opaque: std::ptr::null_mut() };
            if !Discord_RelationshipHandle_User(r, &mut u) {
                continue;
            }
            let status = Discord_UserHandle_Status(&mut u) as i64;
            let mut act: Discord_Activity = std::mem::zeroed();
            let in_app = Discord_UserHandle_GameActivity(&mut u, &mut act);
            if in_app {
                here += 1;
                Discord_Activity_Drop(&mut act);
            }
            // 1 is offline. An invisible friend reads as offline to everyone but themselves.
            if status != 1 {
                online += 1;
                if flag("--status") {
                    let who = if flag("--names") { take(|o| Discord_UserHandle_DisplayName(&mut u, o)) } else { format!("friend {online}") };
                    println!("  {who}: {} ({status}), AudioMosh activity: {}", status_word(status), if in_app { "yes" } else { "no" });
                }
            }
            Discord_UserHandle_Drop(&mut u);
        }
        println!("relationships {}: friends {friends}, not offline {online}, in AudioMosh {here}", rel.size);
        Discord_Client_GetUserGuilds(client, Some(on_guilds), None, std::ptr::null_mut());
    }
}

unsafe extern "C" fn on_guilds(r: *mut Discord_ClientResult, g: Discord_GuildMinimalSpan, _: *mut c_void) {
    if !unsafe { failed("guilds", r) } {
        println!("servers: {}", g.size);
        println!("SPIKE OK");
    }
    DONE.store(true, Ordering::SeqCst);
}

unsafe extern "C" fn on_updated(r: *mut Discord_ClientResult, ud: *mut c_void) {
    if unsafe { failed("update token", r) } {
        return;
    }
    println!("token accepted, connecting");
    unsafe { Discord_Client_Connect((*(ud as *const Ctx)).client) };
}

unsafe extern "C" fn on_token(r: *mut Discord_ClientResult, access: Discord_String, _refresh: Discord_String, kind: Discord_AuthorizationTokenType, expires: i32, scopes: Discord_String, ud: *mut c_void) {
    if unsafe { failed("token exchange", r) } {
        return;
    }
    println!("token: {} chars, expires in {expires} s, scopes: {}", access.size, unsafe { text(scopes) });
    unsafe { Discord_Client_UpdateToken((*(ud as *const Ctx)).client, kind, access, Some(on_updated), None, ud) };
}

unsafe extern "C" fn on_code(r: *mut Discord_ClientResult, code: Discord_String, redirect: Discord_String, ud: *mut c_void) {
    if unsafe { failed("authorize", r) } {
        return;
    }
    let ctx = unsafe { &*(ud as *const Ctx) };
    println!("authorized, redirect {}", unsafe { text(redirect) });
    unsafe { Discord_Client_GetToken(ctx.client, APP_ID, code, s(&ctx.verifier), redirect, Some(on_token), None, ud) };
}

fn main() {
    unsafe {
        println!("SDK {}.{}.{} ({})", Discord_Client_GetVersionMajor(), Discord_Client_GetVersionMinor(), Discord_Client_GetVersionPatch(), take(|o| Discord_Client_GetVersionHash(o)));
        let client = Box::into_raw(Box::new(Discord_Client { opaque: std::ptr::null_mut() }));
        Discord_Client_Init(client);
        Discord_Client_SetApplicationId(client, APP_ID);
        Discord_Client_AddLogCallback(client, Some(on_log), None, std::ptr::null_mut(), Discord_LoggingSeverity_Info);
        let scopes = take(|o| Discord_Client_GetDefaultPresenceScopes(o));
        println!("client made; presence scopes: {scopes}");
        if flag("--load-only") {
            println!("LOAD OK");
            return;
        }

        let mut verifier = Discord_AuthorizationCodeVerifier { opaque: std::ptr::null_mut() };
        Discord_Client_CreateAuthorizationCodeVerifier(client, &mut verifier);
        let ctx = Box::into_raw(Box::new(Ctx { client, verifier: take(|o| Discord_AuthorizationCodeVerifier_Verifier(&mut verifier, o)) }));
        Discord_Client_SetStatusChangedCallback(client, Some(on_status), None, ctx as *mut c_void);

        let mut challenge = Discord_AuthorizationCodeChallenge { opaque: std::ptr::null_mut() };
        Discord_AuthorizationCodeVerifier_Challenge(&mut verifier, &mut challenge);
        let mut args = Discord_AuthorizationArgs { opaque: std::ptr::null_mut() };
        Discord_AuthorizationArgs_Init(&mut args);
        Discord_AuthorizationArgs_SetClientId(&mut args, APP_ID);
        Discord_AuthorizationArgs_SetScopes(&mut args, s(&scopes));
        Discord_AuthorizationArgs_SetCodeChallenge(&mut args, &mut challenge);
        if let Some(path) = std::env::var_os("SPIKE_TOKEN_FILE") {
            // A file holding only an access token, from a sign-in by code done outside the SDK.
            let token = std::fs::read_to_string(path).expect("token file");
            println!("using a token from a file ({} chars)", token.trim().len());
            Discord_Client_UpdateToken(client, Discord_AuthorizationTokenType_Bearer, s(token.trim()), Some(on_updated), None, ctx as *mut c_void);
        } else if flag("--device") {
            // Sign-in by code, for a machine with no browser: the SDK prints or shows a code to
            // approve at discord.com/activate from any other device.
            let mut dargs = Discord_DeviceAuthorizationArgs { opaque: std::ptr::null_mut() };
            Discord_DeviceAuthorizationArgs_Init(&mut dargs);
            Discord_DeviceAuthorizationArgs_SetClientId(&mut dargs, APP_ID);
            Discord_DeviceAuthorizationArgs_SetScopes(&mut dargs, s(&scopes));
            println!("asking Discord for a sign-in code...");
            Discord_Client_GetTokenFromDevice(client, &mut dargs, Some(on_token), None, ctx as *mut c_void);
        } else {
            println!("opening Discord or a browser to sign in...");
            Discord_Client_Authorize(client, &mut args, Some(on_code), None, ctx as *mut c_void);
        }

        let start = Instant::now();
        let mut ready_at = None;
        let mut reported = false;
        while !DONE.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(600) {
            Discord_RunCallbacks();
            if READY.load(Ordering::SeqCst) && !reported {
                let at = *ready_at.get_or_insert_with(Instant::now);
                if at.elapsed() >= SETTLE {
                    reported = true;
                    report(client);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !DONE.load(Ordering::SeqCst) {
            println!("TIMEOUT after 600 s");
        }
    }
}
