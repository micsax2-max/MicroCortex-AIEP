//! Music-theory & violin-technique dataset generator for the Technical Violinist AI.
//!
//! Generates `(note_context_prompt, violin_performance_json)` pairs covering 10 violin
//! playing styles, all 15 `Violin_Samples` articulations, violin string registers
//! (G/D/A/E strings), interval-driven techniques (5th slurs, octave slides, portamento,
//! leading-tone trills), metrical bowing (down/up-bow), vibrato blooming, and rubato.

use crate::rng::Rng;

#[derive(Clone, Copy)]
struct ViolinStyle {
    name: &'static str,
    aliases: &'static [&'static str],
    base_vel: f32,
    vib_scale: f32,
    vib_rate: f32,
    porta_prob: f32,
    rubato_scale: f32,
    attack_ms: f32,
    release_ms: f32,
    prefer_non_vib: bool,
    prefer_pizz: bool,
    prefer_col_legno: bool,
    prefer_short: bool,
}

const STYLES: &[ViolinStyle] = &[
    ViolinStyle {
        name: "romantic",
        aliases: &["romantic", "lyrical", "expressive", "passionate", "lush romantic"],
        base_vel: 0.72,
        vib_scale: 1.0,
        vib_rate: 5.7,
        porta_prob: 0.65,
        rubato_scale: 1.0,
        attack_ms: 24.0,
        release_ms: 130.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: false,
    },
    ViolinStyle {
        name: "baroque",
        aliases: &["baroque", "bach", "historically informed", "crisp baroque"],
        base_vel: 0.64,
        vib_scale: 0.15,
        vib_rate: 5.0,
        porta_prob: 0.05,
        rubato_scale: 0.25,
        attack_ms: 10.0,
        release_ms: 65.0,
        prefer_non_vib: true,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: true,
    },
    ViolinStyle {
        name: "classical",
        aliases: &["classical", "mozart", "haydn", "chamber", "elegant classical"],
        base_vel: 0.66,
        vib_scale: 0.55,
        vib_rate: 5.3,
        porta_prob: 0.20,
        rubato_scale: 0.45,
        attack_ms: 14.0,
        release_ms: 90.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: false,
    },
    ViolinStyle {
        name: "virtuoso",
        aliases: &["virtuoso", "paganini", "fiery", "bravura", "aggressive solo"],
        base_vel: 0.88,
        vib_scale: 0.90,
        vib_rate: 6.3,
        porta_prob: 0.45,
        rubato_scale: 0.75,
        attack_ms: 8.0,
        release_ms: 75.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: true,
    },
    ViolinStyle {
        name: "tragic",
        aliases: &["tragic", "mournful", "melancholy", "dark sul g", "elegy"],
        base_vel: 0.56,
        vib_scale: 0.85,
        vib_rate: 4.9,
        porta_prob: 0.72,
        rubato_scale: 1.15,
        attack_ms: 34.0,
        release_ms: 160.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: false,
    },
    ViolinStyle {
        name: "cinematic",
        aliases: &["cinematic", "soaring", "film score", "epic solo", "emotional"],
        base_vel: 0.78,
        vib_scale: 1.10,
        vib_rate: 5.9,
        porta_prob: 0.60,
        rubato_scale: 0.90,
        attack_ms: 26.0,
        release_ms: 150.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: false,
    },
    ViolinStyle {
        name: "folk",
        aliases: &["folk", "fiddle", "celtic", "energetic dance", "gypsy"],
        base_vel: 0.82,
        vib_scale: 0.35,
        vib_rate: 6.0,
        porta_prob: 0.35,
        rubato_scale: 0.35,
        attack_ms: 7.0,
        release_ms: 55.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: true,
    },
    ViolinStyle {
        name: "pizzicato",
        aliases: &["pizzicato", "plucked", "playful pizz", "light plucked"],
        base_vel: 0.65,
        vib_scale: 0.0,
        vib_rate: 5.0,
        porta_prob: 0.0,
        rubato_scale: 0.30,
        attack_ms: 5.0,
        release_ms: 80.0,
        prefer_non_vib: true,
        prefer_pizz: true,
        prefer_col_legno: false,
        prefer_short: true,
    },
    ViolinStyle {
        name: "modern",
        aliases: &["modern", "contemporary", "eerie", "col legno", "percussive"],
        base_vel: 0.70,
        vib_scale: 0.25,
        vib_rate: 5.5,
        porta_prob: 0.25,
        rubato_scale: 0.50,
        attack_ms: 6.0,
        release_ms: 60.0,
        prefer_non_vib: true,
        prefer_pizz: false,
        prefer_col_legno: true,
        prefer_short: true,
    },
    ViolinStyle {
        name: "impressionist",
        aliases: &["impressionist", "debussy", "delicate", "whisper", "ethereal"],
        base_vel: 0.44,
        vib_scale: 0.65,
        vib_rate: 5.1,
        porta_prob: 0.50,
        rubato_scale: 1.05,
        attack_ms: 38.0,
        release_ms: 170.0,
        prefer_non_vib: false,
        prefer_pizz: false,
        prefer_col_legno: false,
        prefer_short: false,
    },
];

const REGISTERS: &[&str] = &["g_str", "d_str", "a_str", "e_str"];
const BEATS: &[&str] = &["strong", "mid", "weak"];
const PREV_ARTS: &[&str] = &[
    "none",
    "legato",
    "expressive_vib",
    "sustain_vib",
    "staccato",
    "marcato",
    "pizzicato",
    "col_legno",
    "crescendo_expr",
];
const DURS: &[f32] = &[0.25, 0.33, 0.50, 0.75, 1.00, 1.50, 2.00, 3.00, 4.00];
const INTERVALS: &[Option<i32>] = &[
    None,
    Some(0),
    Some(1),
    Some(-1),
    Some(2),
    Some(-2),
    Some(3),
    Some(-3),
    Some(4),
    Some(-4),
    Some(5),
    Some(-5),
    Some(7),
    Some(-7),
    Some(9),
    Some(-9),
    Some(12),
    Some(-12),
];

fn fmt_interval(iv: Option<i32>) -> String {
    match iv {
        None => "none".to_string(),
        Some(0) => "0".to_string(),
        Some(v) if v > 0 => format!("+{v}"),
        Some(v) => format!("{v}"),
    }
}

/// Generate `count` `(prompt, violin_performance_json)` training pairs.
pub fn generate_violin_dataset(count: usize, seed: u64) -> Vec<(String, String)> {
    let mut rng = Rng::new(seed);
    let mut out = Vec::with_capacity(count);

    for _ in 0..count {
        let style = &STYLES[rng.gen_range(STYLES.len())];
        let style_label = style.aliases[rng.gen_range(style.aliases.len())];

        let bpm = match style.name {
            "tragic" | "impressionist" => 54 + rng.gen_range(34) as i32,
            "virtuoso" | "folk" => 110 + rng.gen_range(58) as i32,
            "baroque" | "pizzicato" => 88 + rng.gen_range(48) as i32,
            _ => 66 + rng.gen_range(58) as i32,
        };
        let bpm_bucket = ((bpm + 4) / 8) * 8; // quantize BPM to multiples of 8 for compact generalization

        let pos_step = rng.gen_range(11); // 0.0 .. 1.0 in 0.1 steps
        let pos = pos_step as f32 / 10.0;

        let prev_iv = INTERVALS[rng.gen_range(INTERVALS.len())];
        let next_iv = INTERVALS[rng.gen_range(INTERVALS.len())];
        let dur = DURS[rng.gen_range(DURS.len())];
        let reg = REGISTERS[rng.gen_range(REGISTERS.len())];
        let beat = BEATS[rng.gen_range(BEATS.len())];
        let prev_art = if prev_iv.is_none() {
            "none"
        } else {
            // Bias prev_art toward realistic style defaults 65% of the time.
            if rng.next_f32() < 0.65 {
                style_core_art(style)
            } else {
                PREV_ARTS[1 + rng.gen_range(PREV_ARTS.len() - 1)]
            }
        };

        let prompt = format!(
            "style:{} bpm:{} pos:{:.1} prev:{} next:{} dur:{:.2} reg:{} beat:{} pa:{}",
            style_label,
            bpm_bucket,
            pos,
            fmt_interval(prev_iv),
            fmt_interval(next_iv),
            dur,
            reg,
            beat,
            prev_art
        );

        let json = synthesize_technique(style, bpm, pos, prev_iv, next_iv, dur, reg, beat, prev_art, &mut rng);
        out.push((prompt, json));
    }

    out
}

fn style_core_art(style: &ViolinStyle) -> &'static str {
    if style.prefer_pizz {
        "pizzicato"
    } else if style.prefer_col_legno {
        "col_legno"
    } else {
        match style.name {
            "romantic" | "tragic" | "cinematic" => "expressive_vib",
            "baroque" | "classical" | "impressionist" => "legato",
            "virtuoso" | "folk" => "legato",
            _ => "legato",
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn synthesize_technique(
    style: &ViolinStyle,
    bpm: i32,
    pos: f32,
    prev_iv: Option<i32>,
    next_iv: Option<i32>,
    dur: f32,
    reg: &str,
    beat: &str,
    prev_art: &str,
    rng: &mut Rng,
) -> String {
    let dur_s = dur * (60.0 / bpm as f32);
    let core = style_core_art(style);

    // 1. Choose violin articulation with strong phrase-level continuity (avoid zig-zagging
    //    between different sample timbres on every note!). Only switch away from `prev_art`
    //    for a clear musical trigger (very short note, explicit ornament, or phrase start).
    let art: &'static str = if style.prefer_pizz {
        "pizzicato"
    } else if style.prefer_col_legno {
        if dur <= 0.50 {
            "col_legno"
        } else if beat == "strong" && prev_art == "none" {
            "marcato_non_vib"
        } else {
            "col_legno"
        }
    } else if prev_iv == Some(-12) && dur >= 0.75 && !style.prefer_non_vib {
        "slide_octave_down"
    } else if (next_iv == Some(-1) || next_iv == Some(1))
        && dur >= 1.25
        && pos >= 0.8
        && (style.name == "baroque" || style.name == "classical")
    {
        "trill_half"
    } else if dur_s < 0.24 {
        // Very fast note: crisp staccato (or ricochet on virtuoso repeated notes)
        if style.name == "virtuoso" && prev_iv == Some(0) {
            "ricochet"
        } else {
            "staccato"
        }
    } else if style.prefer_short && dur_s < 0.36 {
        "staccato"
    } else if matches!(
        prev_art,
        "legato" | "expressive_vib" | "sustain_vib" | "crescendo_expr"
    ) {
        // Stay cohesive with the phrase's active bowed timbre!
        match prev_art {
            "expressive_vib" => "expressive_vib",
            "sustain_vib" => "sustain_vib",
            "crescendo_expr" => "expressive_vib",
            _ => "legato",
        }
    } else if prev_art == "staccato" && dur_s < 0.48 {
        // Keep a staccato run cohesive until a longer lyrical note arrives.
        "staccato"
    } else if beat == "strong" && (style.name == "virtuoso" || style.name == "folk") && dur_s < 0.65 {
        "marcato"
    } else {
        // Phrase start or returning from a short run -> establish the style's signature core timbre.
        core
    };

    // 2. Bow direction: down-bow on strong beats / phrase starts / accents; up-bow on weak pick-ups.
    let bow = match beat {
        "strong" => "down",
        "weak" => "up",
        _ => {
            if pos < 0.2 || art == "marcato" || art == "marcato_non_vib" {
                "down"
            } else {
                "up"
            }
        }
    };

    // 3. Phrase-arch dynamic velocity (bell arch peaking around pos=0.55..0.65).
    let arch = 1.0 - ((pos - 0.58) / 0.62).powi(2).clamp(0.0, 1.0);
    let beat_boost = match beat {
        "strong" => 0.08,
        "weak" => -0.06,
        _ => 0.0,
    };
    let reg_boost = match reg {
        "e_str" => 0.05,
        "g_str" => 0.02,
        _ => 0.0,
    };
    let vel = (style.base_vel - 0.10 + 0.20 * arch + beat_boost + reg_boost).clamp(0.22, 0.98);

    // 4. 3-point expression curve [start, mid, end].
    let (e0, e1, e2): (f32, f32, f32) = match art {
        "crescendo" | "crescendo_expr" => (0.62, 0.92, 1.15),
        "marcato" | "marcato_non_vib" => (1.12, 0.95, 0.72),
        "pizzicato" | "staccato" | "col_legno" | "ricochet" => (1.0, 1.0, 0.9),
        _ if pos >= 0.85 => (0.92, 0.80, 0.48), // phrase cadence diminuendo
        _ if dur_s >= 0.8 => (0.72, 1.06, 0.78), // classic messa di voce swell
        _ => (0.88, 1.0, 0.88),
    };

    // 5. Vibrato depth (cents), rate (Hz), and onset delay (s).
    let (vib, vr, vd): (i32, f32, f32) = match art {
        "pizzicato" | "staccato" | "col_legno" | "marcato_non_vib" | "ricochet" | "trill_half" => {
            (0, 5.2, 0.15)
        }
        _ if dur_s < 0.32 => (0, style.vib_rate, 0.14),
        _ => {
            let reg_vib = match reg {
                "g_str" => 1.15,
                "e_str" => 1.10,
                _ => 1.0,
            };
            let depth = ((12.0 + 14.0 * arch) * style.vib_scale * reg_vib).round() as i32;
            let rate = (style.vib_rate + (arch - 0.5) * 0.5).clamp(4.6, 6.6);
            let delay = (0.10 + 0.12 * (1.0 - arch)).clamp(0.08, 0.26);
            (depth.clamp(0, 32), rate, delay)
        }
    };

    // 6. Portamento glide (ms) on expressive leaps (>= 4 semitones).
    let porta: i32 = if let Some(iv) = prev_iv {
        let abs_iv = iv.abs();
        if abs_iv >= 4
            && !matches!(art, "pizzicato" | "staccato" | "col_legno" | "slide_octave_down" | "slur_5th")
            && dur_s >= 0.45
            && (rng.next_f32() < style.porta_prob || (abs_iv >= 7 && style.porta_prob >= 0.45))
        {
            ((45.0 + (abs_iv.min(12) as f32) * 4.5) * (0.7 + 0.4 * arch)).round() as i32
        } else {
            0
        }
    } else {
        0
    };

    // 7. Bow attack & release shaping.
    let atk = match art {
        "marcato" | "marcato_non_vib" | "staccato" | "ricochet" => 7,
        "pizzicato" | "col_legno" => 5,
        _ => (style.attack_ms * (0.85 + 0.3 * (1.0 - vel))).round() as i32,
    };
    let rel = match art {
        "staccato" | "ricochet" | "col_legno" => 45,
        "pizzicato" => 80,
        _ => (style.release_ms * (0.85 + 0.3 * pos)).round() as i32,
    };

    // 8. Expressive rubato timing offset (ms): slight stretch at peak/cadence, forward push on rises.
    let rubato_raw = if pos >= 0.85 {
        22.0 * style.rubato_scale
    } else if pos >= 0.45 && pos <= 0.65 {
        12.0 * style.rubato_scale
    } else if pos >= 0.15 && pos < 0.45 {
        -6.0 * style.rubato_scale
    } else {
        0.0
    };
    let rubato = (rubato_raw.round() as i32).clamp(-25, 35);

    // 9. Sample start (`ss`) & sample end (`se`) normalized slice points (0.00..1.00).
    let (ss, se): (f32, f32) = match art {
        "pizzicato" | "marcato" | "marcato_non_vib" | "ricochet" | "slur_5th" | "slide_octave_down" => {
            (0.00, 1.00)
        }
        "staccato" | "col_legno" => {
            let end = if dur <= 0.33 { 0.60 } else { 0.95 };
            (0.00, end)
        }
        "crescendo" | "crescendo_expr" => {
            if pos >= 0.55 || dur_s < 1.2 {
                (0.30, 0.88) // jump straight into the crescendo swell peak
            } else {
                (0.06, 0.98)
            }
        }
        "trill_half" => {
            let start = if prev_iv.is_some() { 0.08 } else { 0.00 };
            let end = if dur_s < 0.7 { 0.65 } else { 0.95 };
            (start, end)
        }
        // Legato, slur, sustain_vib, expressive_vib
        _ => {
            let start: f32 = if prev_iv.is_none() || (beat == "strong" && style.name == "baroque") {
                0.00
            } else if style.name == "impressionist" || style.name == "tragic" {
                if pos >= 0.8 { 0.32 } else { 0.18 }
            } else if matches!(art, "expressive_vib" | "sustain_vib") && pos >= 0.4 && pos <= 0.7 {
                0.24 // bloom directly into vibrato core at phrase peak
            } else if matches!(art, "legato" | "slur") && prev_iv.is_some() {
                0.12 // smooth re-bowing without heavy bow scratch
            } else {
                0.06
            };
            let end: f32 = if pos >= 0.85 {
                1.00 // natural phrase-end decay
            } else if dur_s < 0.55 {
                (start + 0.42).min(0.85)
            } else if dur_s < 1.1 {
                (start + 0.62).min(0.92)
            } else {
                0.96
            };
            (start, end.max(start + 0.25).min(1.00))
        }
    };

    format!(
        r#"{{"art":"{}","bow":"{}","vel":{:.2},"expr":[{:.2},{:.2},{:.2}],"vib":{},"vr":{:.1},"vd":{:.2},"porta":{},"atk":{},"rel":{},"rubato":{},"ss":{:.2},"se":{:.2}}}"#,
        art, bow, vel, e0, e1, e2, vib, vr, vd, porta, atk, rel, rubato, ss, se
    )
}
