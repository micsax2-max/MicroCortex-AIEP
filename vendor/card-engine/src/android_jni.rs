//! Zero-dependency raw C-ABI JNI bridge for Android (`com.cards.tablet.NativeCardEngine`).
//! Exposes our Rust `SolitaireSession` and full 40-game `card-engine` catalog directly
//! to the Kotlin / Jetpack Compose tablet frontend without external crate downloads.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use crate::casino_session::CasinoSession;
use crate::core::CardId;
use crate::universal_session::UniversalSession;
use crate::registry::{create_game, find_by_slug};
use crate::solitaire_session::{SolitaireMode, SolitaireSession};
use crate::GameStatus;
use crate::Rng;

// Minimal JNI ABI definitions (matches Android NDK <jni.h> 64-bit / 32-bit layouts).
pub type JniEnv = *mut *const JniNativeInterface;
pub type JObject = *mut c_void;
pub type JClass = JObject;
pub type JString = JObject;
pub type JLong = i64;
pub type JInt = c_int;
pub type JBoolean = u8;

#[repr(C)]
pub struct JniNativeInterface {
    reserved0: *mut c_void,
    reserved1: *mut c_void,
    reserved2: *mut c_void,
    reserved3: *mut c_void,
    // Indices 4..166 skipped via padding array so NewStringUTF (167), GetStringUTFChars (169),
    // and ReleaseStringUTFChars (170) sit at their exact JNI spec table offsets!
    _pad_4_to_166: [*mut c_void; 163],
    pub new_string_utf: unsafe extern "C" fn(env: JniEnv, utf: *const c_char) -> JString,
    _pad_168: *mut c_void,
    pub get_string_utf_chars:
        unsafe extern "C" fn(env: JniEnv, s: JString, is_copy: *mut JBoolean) -> *const c_char,
    pub release_string_utf_chars:
        unsafe extern "C" fn(env: JniEnv, s: JString, chars: *const c_char),
}

unsafe fn jstring_to_rust(env: JniEnv, js: JString) -> String {
    if env.is_null() || js.is_null() {
        return String::new();
    }
    let vtable = *env;
    let ptr = ((*vtable).get_string_utf_chars)(env, js, std::ptr::null_mut());
    if ptr.is_null() {
        return String::new();
    }
    let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    ((*vtable).release_string_utf_chars)(env, js, ptr);
    s
}

unsafe fn rust_to_jstring(env: JniEnv, s: &str) -> JString {
    if env.is_null() {
        return std::ptr::null_mut();
    }
    let cstr = CString::new(s).unwrap_or_else(|_| CString::new("").unwrap());
    let vtable = *env;
    ((*vtable).new_string_utf)(env, cstr.as_ptr())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeNewGame(
    env: JniEnv,
    _class: JClass,
    slug: JString,
    seed: JLong,
) -> JLong {
    let slug_str = jstring_to_rust(env, slug);
    let mode = SolitaireMode::from_slug(&slug_str);
    let session = Box::new(SolitaireSession::new(mode, seed as u64));
    Box::into_raw(session) as JLong
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeGetBoardJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{}");
    }
    let session = &*(handle as *const SolitaireSession);
    rust_to_jstring(env, &session.board_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeDrawStock(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut SolitaireSession);
    let ok = session.draw_stock();
    let json = format!("{{\"ok\":{},\"board\":{}}}", ok, session.board_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeMoveCard(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    card_id: JLong,
    target_zone: JString,
    target_index: JInt,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut SolitaireSession);
    let zone = jstring_to_rust(env, target_zone);
    let ok = session.move_card(CardId(card_id as u64), &zone, target_index.max(0) as usize);
    let json = format!("{{\"ok\":{},\"board\":{}}}", ok, session.board_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeQuickTap(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    card_id: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut SolitaireSession);
    let ok = session.quick_tap(CardId(card_id as u64));
    let json = format!("{{\"ok\":{},\"board\":{}}}", ok, session.board_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeUndo(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut SolitaireSession);
    let ok = session.undo();
    let json = format!("{{\"ok\":{},\"board\":{}}}", ok, session.board_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeGetCatalogJson(
    env: JniEnv,
    _class: JClass,
) -> JString {
    rust_to_jstring(env, &SolitaireSession::catalog_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeSimulateEngineGame(
    env: JniEnv,
    _class: JClass,
    slug: JString,
    seed: JLong,
) -> JString {
    let slug_str = jstring_to_rust(env, slug);
    if let Some(spec) = find_by_slug(&slug_str) {
        let mut game = create_game(spec.id, None, seed as u64);
        let mut rng = Rng::from_seed((seed as u64) ^ 0xA5A5);
        let mut steps = 0usize;
        while matches!(game.status(), GameStatus::InProgress) && steps < 200 {
            let acts = game.legal_actions();
            if acts.is_empty() {
                break;
            }
            let idx = rng.gen_range(acts.len());
            if game.apply_action(acts[idx].clone()).is_err() {
                break;
            }
            steps += 1;
        }
        let outcome = match game.status() {
            GameStatus::InProgress => format!("Simulated {} steps | {}", steps, game.summary()),
            GameStatus::Finished { reason, .. } => {
                format!("Finished in {} steps: {}", steps, reason)
            }
        };
        rust_to_jstring(env, &outcome)
    } else {
        rust_to_jstring(env, "Unknown game slug")
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeDestroy(
    _env: JniEnv,
    _class: JClass,
    handle: JLong,
) {
    if handle != 0 {
        let _ = Box::from_raw(handle as *mut SolitaireSession);
    }
}

// ---------------------------------------------------------------------------
// Traditional & Casino Suite JNI (Poker, Blackjack, Baccarat, Bridge)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeNewCasino(
    env: JniEnv,
    _class: JClass,
    slug: JString,
    bankroll: JLong,
    seed: JLong,
) -> JLong {
    let slug_str = jstring_to_rust(env, slug);
    let session = Box::new(CasinoSession::new(&slug_str, bankroll, seed as u64));
    Box::into_raw(session) as JLong
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeCasinoStateJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{}");
    }
    let session = &*(handle as *const CasinoSession);
    rust_to_jstring(env, &session.state_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeCasinoAction(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    action: JString,
    arg1: JLong,
    arg2: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut CasinoSession);
    let act_str = jstring_to_rust(env, action);
    let ok = session.apply(&act_str, arg1, arg2);
    let json = format!("{{\"ok\":{},\"state\":{}}}", ok, session.state_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeDestroyCasino(
    _env: JniEnv,
    _class: JClass,
    handle: JLong,
) {
    if handle != 0 {
        let _ = Box::from_raw(handle as *mut CasinoSession);
    }
}

// ---------------------------------------------------------------------------
// Universal Interactive Table JNI (All 29 Remaining Games across 5 Families)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeNewUniversal(
    env: JniEnv,
    _class: JClass,
    slug: JString,
    seed: JLong,
) -> JLong {
    let slug_str = jstring_to_rust(env, slug);
    let session = Box::new(UniversalSession::new(&slug_str, seed as u64));
    Box::into_raw(session) as JLong
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeUniversalStateJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{}");
    }
    let session = &*(handle as *const UniversalSession);
    rust_to_jstring(env, &session.state_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeUniversalAction(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    action_index: JInt,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut UniversalSession);
    let ok = session.apply_action_index(action_index.max(0) as usize);
    let json = format!("{{\"ok\":{},\"state\":{}}}", ok, session.state_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeUniversalTapCard(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    card_id: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false}");
    }
    let session = &mut *(handle as *mut UniversalSession);
    let ok = session.apply_card_tap(card_id as u64);
    let json = format!("{{\"ok\":{},\"state\":{}}}", ok, session.state_json());
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_cards_tablet_NativeCardEngine_nativeDestroyUniversal(
    _env: JniEnv,
    _class: JClass,
    handle: JLong,
) {
    if handle != 0 {
        let _ = Box::from_raw(handle as *mut UniversalSession);
    }
}
