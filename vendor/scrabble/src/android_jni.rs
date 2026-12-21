//! Zero-dependency raw C-ABI JNI bridge for Android (`com.scrabble.tablet.NativeScrabbleEngine`).
//! Exposes the Rust 15x15 Scrabble engine, 267,750-word dictionary, and anchor-based AI
//! directly to the Kotlin / Jetpack Compose tablet frontend.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use crate::game::{escape_json, Placement, ScrabbleGame};
use crate::utils::trieguy::Dictionary;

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

fn parse_placements(spec: &str) -> Vec<Placement> {
    let mut out = Vec::new();
    for part in spec.split(';').filter(|p| !p.trim().is_empty()) {
        let fields: Vec<&str> = part.split(',').collect();
        if fields.len() >= 4 {
            if let (Ok(row), Ok(col), Ok(rack_index)) = (
                fields[0].trim().parse::<usize>(),
                fields[1].trim().parse::<usize>(),
                fields[2].trim().parse::<usize>(),
            ) {
                let assigned_letter = fields[3]
                    .trim()
                    .chars()
                    .next()
                    .unwrap_or('A')
                    .to_ascii_uppercase();
                out.push(Placement {
                    row,
                    col,
                    rack_index,
                    assigned_letter,
                });
            }
        }
    }
    out
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeCreateGame(
    _env: JniEnv,
    _class: JClass,
    vs_ai: JBoolean,
    ai_difficulty: JInt,
) -> JLong {
    let game = Box::new(ScrabbleGame::new(
        vs_ai != 0,
        ai_difficulty.clamp(0, 2) as u8,
    ));
    Box::into_raw(game) as JLong
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeDestroyGame(
    _env: JniEnv,
    _class: JClass,
    handle: JLong,
) {
    if handle != 0 {
        let _ = Box::from_raw(handle as *mut ScrabbleGame);
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeGetStateJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{}");
    }
    let game = &*(handle as *const ScrabbleGame);
    rust_to_jstring(env, &game.to_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeEvaluateMoveJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    placements_spec: JString,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false,\"error\":\"Invalid game handle\"}");
    }
    let game = &*(handle as *const ScrabbleGame);
    let spec = jstring_to_rust(env, placements_spec);
    let placements = parse_placements(&spec);
    let json = match game.evaluate_placements(game.current_player, &placements) {
        Ok(ev) => format!(
            "{{\"ok\":true,\"word\":\"{}\",\"score\":{},\"bingo\":{}}}",
            escape_json(&ev.primary_word),
            ev.score,
            ev.is_bingo
        ),
        Err(e) => format!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&e)),
    };
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativePlayMoveJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    placements_spec: JString,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false,\"error\":\"Invalid game handle\"}");
    }
    let game = &mut *(handle as *mut ScrabbleGame);
    let spec = jstring_to_rust(env, placements_spec);
    let placements = parse_placements(&spec);
    let json = match game.play_placements(&placements) {
        Ok(ev) => format!(
            "{{\"ok\":true,\"word\":\"{}\",\"score\":{},\"bingo\":{},\"state\":{}}}",
            escape_json(&ev.primary_word),
            ev.score,
            ev.is_bingo,
            game.to_json()
        ),
        Err(e) => format!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&e)),
    };
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativePlayAiTurnJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false,\"error\":\"Invalid game handle\"}");
    }
    let game = &mut *(handle as *mut ScrabbleGame);
    let json = match game.play_ai_turn() {
        Ok(_) => format!("{{\"ok\":true,\"state\":{}}}", game.to_json()),
        Err(e) => format!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&e)),
    };
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativePassTurnJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false,\"error\":\"Invalid game handle\"}");
    }
    let game = &mut *(handle as *mut ScrabbleGame);
    let json = match game.pass_turn() {
        Ok(()) => format!("{{\"ok\":true,\"state\":{}}}", game.to_json()),
        Err(e) => format!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&e)),
    };
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeSwapTilesJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    indices_spec: JString,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false,\"error\":\"Invalid game handle\"}");
    }
    let game = &mut *(handle as *mut ScrabbleGame);
    let spec = jstring_to_rust(env, indices_spec);
    let indices: Vec<usize> = spec
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect();
    let json = match game.swap_tiles(&indices) {
        Ok(()) => format!("{{\"ok\":true,\"state\":{}}}", game.to_json()),
        Err(e) => format!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&e)),
    };
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeShuffleRackJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{}");
    }
    let game = &mut *(handle as *mut ScrabbleGame);
    game.shuffle_current_rack();
    rust_to_jstring(env, &game.to_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeSetAiDifficultyJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
    ai_difficulty: JInt,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{}");
    }
    let game = &mut *(handle as *mut ScrabbleGame);
    game.set_ai_difficulty(ai_difficulty.clamp(0, 2) as u8);
    rust_to_jstring(env, &game.to_json())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeComputeHintJson(
    env: JniEnv,
    _class: JClass,
    handle: JLong,
) -> JString {
    if handle == 0 {
        return rust_to_jstring(env, "{\"ok\":false,\"error\":\"Invalid game handle\"}");
    }
    let game = &*(handle as *const ScrabbleGame);
    let json = match game.compute_hint() {
        Some(cand) => {
            let mut s = format!(
                "{{\"ok\":true,\"word\":\"{}\",\"score\":{},\"placements\":[",
                escape_json(&cand.eval.primary_word),
                cand.eval.score
            );
            for (idx, p) in cand.placements.iter().enumerate() {
                if idx > 0 {
                    s.push(',');
                }
                s.push_str(&format!(
                    "{{\"r\":{},\"c\":{},\"i\":{},\"l\":\"{}\"}}",
                    p.row, p.col, p.rack_index, p.assigned_letter
                ));
            }
            s.push_str("]}");
            s
        }
        None => "{\"ok\":false,\"error\":\"No valid move found for this rack.\"}".to_string(),
    };
    rust_to_jstring(env, &json)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_scrabble_tablet_NativeScrabbleEngine_nativeCheckWord(
    env: JniEnv,
    _class: JClass,
    word: JString,
) -> JBoolean {
    let w = jstring_to_rust(env, word).trim().to_ascii_uppercase();
    if Dictionary::global().contains(&w) {
        1
    } else {
        0
    }
}
