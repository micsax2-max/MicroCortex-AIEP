//! Synthetic + music-theory-grounded dataset generator for the SoundStages AI Conductor.
//!
//! Generates `(prompt, aiep_conductor_json)` pairs covering 16 conducting styles,
//! instrument-aware performance nuances, BPM scaling, and compositional modifiers
//! (rubato, pocket push/pull, chord roll, phrase arch, articulation, breath, ritardando).

use crate::rng::Rng;

#[derive(Clone, Copy)]
struct Archetype {
    style: &'static str,
    prompts: &'static [&'static str],
    rubato: f32,
    tempo_drift: f32,
    phrase_arch: f32,
    push_ms: i32,
    chord_roll_ms: i32,
    accent: f32,
    legato: f32,
    breath_ms: i32,
    jitter_ms: i32,
    rit_end: f32,
}

const ARCHETYPES: &[Archetype] = &[
    Archetype {
        style: "romantic_rubato",
        prompts: &[
            "romantic rubato",
            "chopin style expressive rubato",
            "passionate romantic orchestra",
            "expressive emotional phrasing",
            "sweeping romantic performance",
            "lush expressive rubato feel",
        ],
        rubato: 0.65,
        tempo_drift: 0.08,
        phrase_arch: 0.75,
        push_ms: 4,
        chord_roll_ms: 18,
        accent: 0.45,
        legato: 1.04,
        breath_ms: 42,
        jitter_ms: 6,
        rit_end: 0.16,
    },
    Archetype {
        style: "classical_poise",
        prompts: &[
            "classical mozart poise",
            "balanced classical performance",
            "elegant classical phrasing",
            "refined haydn style",
            "clean classical articulation",
            "graceful classical feel",
        ],
        rubato: 0.25,
        tempo_drift: 0.03,
        phrase_arch: 0.50,
        push_ms: 0,
        chord_roll_ms: 8,
        accent: 0.55,
        legato: 0.92,
        breath_ms: 26,
        jitter_ms: 4,
        rit_end: 0.08,
    },
    Archetype {
        style: "baroque_crisp",
        prompts: &[
            "baroque crisp bach",
            "precise baroque harpsichord feel",
            "articulate baroque chamber",
            "detache baroque phrasing",
            "steady baroque pulse",
            "clean baroque counterpoint",
        ],
        rubato: 0.10,
        tempo_drift: 0.02,
        phrase_arch: 0.35,
        push_ms: -2,
        chord_roll_ms: 12,
        accent: 0.60,
        legato: 0.78,
        breath_ms: 18,
        jitter_ms: 3,
        rit_end: 0.06,
    },
    Archetype {
        style: "cinematic_swell",
        prompts: &[
            "cinematic film score swell",
            "epic movie soundtrack",
            "dramatic orchestral swell",
            "emotional cinema strings",
            "hans zimmer style swell",
            "wide cinematic breathing",
        ],
        rubato: 0.45,
        tempo_drift: 0.06,
        phrase_arch: 0.85,
        push_ms: 8,
        chord_roll_ms: 10,
        accent: 0.40,
        legato: 1.08,
        breath_ms: 48,
        jitter_ms: 5,
        rit_end: 0.14,
    },
    Archetype {
        style: "jazz_laidback",
        prompts: &[
            "laid back jazz swing",
            "smoky late night jazz",
            "relaxed jazz piano feel",
            "behind the beat jazz",
            "cool jazz club groove",
            "warm lounge jazz phrasing",
        ],
        rubato: 0.20,
        tempo_drift: 0.02,
        phrase_arch: 0.45,
        push_ms: 14,
        chord_roll_ms: 16,
        accent: 0.55,
        legato: 0.94,
        breath_ms: 24,
        jitter_ms: 8,
        rit_end: 0.06,
    },
    Archetype {
        style: "neosoul_drunk",
        prompts: &[
            "neo soul drunk groove",
            "dilla style unquantized pocket",
            "loose neo soul keys",
            "wobbly off grid soul",
            "heavy laid back pocket",
            "humanized neo soul feel",
        ],
        rubato: 0.15,
        tempo_drift: 0.02,
        phrase_arch: 0.40,
        push_ms: 18,
        chord_roll_ms: 22,
        accent: 0.50,
        legato: 0.96,
        breath_ms: 20,
        jitter_ms: 12,
        rit_end: 0.04,
    },
    Archetype {
        style: "acoustic_strum",
        prompts: &[
            "natural acoustic guitar strum",
            "fingerpicked acoustic feel",
            "warm folk guitar",
            "organic strummed chords",
            "campfire acoustic performance",
            "human guitar picking",
        ],
        rubato: 0.25,
        tempo_drift: 0.03,
        phrase_arch: 0.45,
        push_ms: 2,
        chord_roll_ms: 28,
        accent: 0.60,
        legato: 0.98,
        breath_ms: 22,
        jitter_ms: 7,
        rit_end: 0.08,
    },
    Archetype {
        style: "solo_piano",
        prompts: &[
            "intimate solo piano",
            "live concert pianist",
            "expressive piano ballad",
            "natural piano touch",
            "solo pianist breathing",
            "human grand piano feel",
        ],
        rubato: 0.55,
        tempo_drift: 0.06,
        phrase_arch: 0.70,
        push_ms: 4,
        chord_roll_ms: 20,
        accent: 0.50,
        legato: 1.02,
        breath_ms: 36,
        jitter_ms: 6,
        rit_end: 0.14,
    },
    Archetype {
        style: "chamber_strings",
        prompts: &[
            "chamber string quartet",
            "expressive live violin",
            "ensemble strings breathing",
            "warm acoustic cello",
            "lyrical string section",
            "natural bowed strings",
        ],
        rubato: 0.50,
        tempo_drift: 0.05,
        phrase_arch: 0.75,
        push_ms: 6,
        chord_roll_ms: 8,
        accent: 0.40,
        legato: 1.06,
        breath_ms: 40,
        jitter_ms: 5,
        rit_end: 0.12,
    },
    Archetype {
        style: "brass_punch",
        prompts: &[
            "punchy orchestral brass",
            "bold horn section",
            "tight heroic fanfare",
            "crisp brass stabs",
            "energetic trumpet lead",
            "assertive brass ensemble",
        ],
        rubato: 0.15,
        tempo_drift: 0.02,
        phrase_arch: 0.55,
        push_ms: -6,
        chord_roll_ms: 4,
        accent: 0.75,
        legato: 0.84,
        breath_ms: 32,
        jitter_ms: 4,
        rit_end: 0.04,
    },
    Archetype {
        style: "tight_groove",
        prompts: &[
            "tight studio groove",
            "funky clavinet pocket",
            "crisp pop rhythm",
            "locked in session player",
            "subtle studio humanize",
            "clean tight performance",
        ],
        rubato: 0.05,
        tempo_drift: 0.01,
        phrase_arch: 0.25,
        push_ms: -2,
        chord_roll_ms: 6,
        accent: 0.70,
        legato: 0.82,
        breath_ms: 10,
        jitter_ms: 4,
        rit_end: 0.0,
    },
    Archetype {
        style: "waltz_lilt",
        prompts: &[
            "viennese waltz lilt",
            "lilting 3/4 waltz",
            "swaying ballroom waltz",
            "graceful waltz phrasing",
            "flowing dance lilt",
            "romantic waltz rubato",
        ],
        rubato: 0.45,
        tempo_drift: 0.05,
        phrase_arch: 0.60,
        push_ms: 6,
        chord_roll_ms: 14,
        accent: 0.70,
        legato: 0.98,
        breath_ms: 28,
        jitter_ms: 6,
        rit_end: 0.10,
    },
    Archetype {
        style: "ballad_intimate",
        prompts: &[
            "intimate slow ballad",
            "gentle tender performance",
            "delicate fragile phrasing",
            "soft emotional ballad",
            "slow heartfelt feel",
            "whispered acoustic ballad",
        ],
        rubato: 0.60,
        tempo_drift: 0.07,
        phrase_arch: 0.70,
        push_ms: 10,
        chord_roll_ms: 24,
        accent: 0.35,
        legato: 1.05,
        breath_ms: 52,
        jitter_ms: 7,
        rit_end: 0.18,
    },
    Archetype {
        style: "virtuoso_urgent",
        prompts: &[
            "urgent virtuoso solo",
            "driving passionate tempo",
            "ahead of the beat energy",
            "intense dramatic rush",
            "energetic concert solo",
            "forward leaning drive",
        ],
        rubato: 0.35,
        tempo_drift: 0.04,
        phrase_arch: 0.65,
        push_ms: -10,
        chord_roll_ms: 6,
        accent: 0.65,
        legato: 0.90,
        breath_ms: 20,
        jitter_ms: 5,
        rit_end: 0.06,
    },
    Archetype {
        style: "folk_organic",
        prompts: &[
            "organic folk flute",
            "celtic traditional feel",
            "lively acoustic folk",
            "earthy live band feel",
            "natural woodwind phrasing",
            "warm traditional performance",
        ],
        rubato: 0.30,
        tempo_drift: 0.04,
        phrase_arch: 0.55,
        push_ms: 2,
        chord_roll_ms: 16,
        accent: 0.55,
        legato: 0.94,
        breath_ms: 36,
        jitter_ms: 7,
        rit_end: 0.08,
    },
    Archetype {
        style: "ambient_float",
        prompts: &[
            "floating ambient drift",
            "dreamy weightless pads",
            "ethereal slow breathing",
            "soft meditative drift",
            "gentle floating texture",
            "spacious atmospheric feel",
        ],
        rubato: 0.50,
        tempo_drift: 0.06,
        phrase_arch: 0.60,
        push_ms: 12,
        chord_roll_ms: 26,
        accent: 0.20,
        legato: 1.12,
        breath_ms: 60,
        jitter_ms: 8,
        rit_end: 0.12,
    },
];

#[derive(Clone, Copy)]
struct InstrumentBias {
    name: &'static str,
    push_delta: i32,
    roll_delta: i32,
    legato_delta: f32,
    breath_delta: i32,
}

const INSTRUMENTS: &[InstrumentBias] = &[
    InstrumentBias { name: "piano", push_delta: 0, roll_delta: 4, legato_delta: 0.0, breath_delta: 0 },
    InstrumentBias { name: "strings", push_delta: 4, roll_delta: -4, legato_delta: 0.04, breath_delta: 6 },
    InstrumentBias { name: "violin", push_delta: 2, roll_delta: -6, legato_delta: 0.04, breath_delta: 6 },
    InstrumentBias { name: "cello", push_delta: 4, roll_delta: -6, legato_delta: 0.04, breath_delta: 8 },
    InstrumentBias { name: "flute", push_delta: 0, roll_delta: -6, legato_delta: 0.02, breath_delta: 12 },
    InstrumentBias { name: "woodwinds", push_delta: 2, roll_delta: -6, legato_delta: 0.02, breath_delta: 10 },
    InstrumentBias { name: "brass", push_delta: -4, roll_delta: -6, legato_delta: -0.04, breath_delta: 8 },
    InstrumentBias { name: "guitar", push_delta: 0, roll_delta: 10, legato_delta: 0.0, breath_delta: -4 },
    InstrumentBias { name: "harp", push_delta: 2, roll_delta: 14, legato_delta: 0.04, breath_delta: 0 },
    InstrumentBias { name: "synth", push_delta: 0, roll_delta: 0, legato_delta: 0.0, breath_delta: -4 },
    InstrumentBias { name: "bass", push_delta: 2, roll_delta: -8, legato_delta: -0.02, breath_delta: -6 },
    InstrumentBias { name: "orchestra", push_delta: 4, roll_delta: 0, legato_delta: 0.02, breath_delta: 6 },
];

fn pick<'a, T>(rng: &mut Rng, slice: &'a [T]) -> &'a T {
    &slice[rng.gen_range(slice.len())]
}

fn q05(v: f32, lo: f32, hi: f32) -> f32 {
    let clamped = v.clamp(lo, hi);
    (clamped * 20.0).round() / 20.0
}

fn q02(v: f32, lo: f32, hi: f32) -> f32 {
    let clamped = v.clamp(lo, hi);
    (clamped * 50.0).round() / 50.0
}

fn q2_int(v: i32, lo: i32, hi: i32) -> i32 {
    let c = v.clamp(lo, hi);
    ((c as f32 / 2.0).round() as i32) * 2
}

/// Generate `count` `(prompt, aiep_conductor_json)` training pairs.
pub fn generate_conductor_dataset(count: usize, seed: u64) -> Vec<(String, String)> {
    let mut rng = Rng::new(seed);
    let prefixes = [
        "", "", "", "", "make it ", "play with ", "conduct with ", "give it a ", "add ",
    ];
    let bpms = [60u32, 72, 84, 96, 108, 120, 132, 148];

    let mut pairs = Vec::with_capacity(count);
    for _ in 0..count {
        let arch = *pick(&mut rng, ARCHETYPES);
        let base_prompt = *pick(&mut rng, arch.prompts);
        let prefix = *pick(&mut rng, &prefixes);

        let mut rubato = arch.rubato;
        let mut tempo_drift = arch.tempo_drift;
        let mut phrase_arch = arch.phrase_arch;
        let mut push_ms = arch.push_ms;
        let mut chord_roll_ms = arch.chord_roll_ms;
        let mut accent = arch.accent;
        let mut legato = arch.legato;
        let mut breath_ms = arch.breath_ms;
        let mut jitter_ms = arch.jitter_ms;
        let mut rit_end = arch.rit_end;

        let mut prompt_parts: Vec<String> = Vec::new();
        prompt_parts.push(format!("{}{}", prefix, base_prompt));

        // Optional instrument + BPM context header (matches SoundStages runtime format)
        let use_context = rng.gen_range(10) < 6;
        let ctx_header = if use_context {
            let inst = *pick(&mut rng, INSTRUMENTS);
            let bpm = *pick(&mut rng, &bpms);
            push_ms += inst.push_delta;
            chord_roll_ms += inst.roll_delta;
            legato += inst.legato_delta;
            breath_ms += inst.breath_delta;

            // Slow tempi allow slightly broader rubato & breath; fast tempi tighten ms offsets
            if bpm <= 76 {
                rubato += 0.05;
                breath_ms += 6;
                chord_roll_ms += 4;
            } else if bpm >= 130 {
                rubato -= 0.05;
                breath_ms -= 8;
                chord_roll_ms -= 4;
                jitter_ms -= 2;
            }
            Some(format!("inst={} bpm={} | ", inst.name, bpm))
        } else {
            None
        };

        // Apply 0, 1, or 2 natural-language conducting modifiers
        let n_mods = match rng.gen_range(10) {
            0..=2 => 0,
            3..=7 => 1,
            _ => 2,
        };
        let mut used_cat = [false; 9];
        for _ in 0..n_mods {
            let cat = rng.gen_range(9);
            if used_cat[cat] {
                continue;
            }
            used_cat[cat] = true;
            match cat {
                0 => {
                    if rng.gen_range(2) == 0 {
                        rubato += 0.20;
                        tempo_drift += 0.03;
                        prompt_parts.push(
                            (*pick(&mut rng, &["more rubato", "heavy rubato", "free tempo breathing"]))
                                .to_string(),
                        );
                    } else {
                        rubato -= 0.20;
                        tempo_drift -= 0.02;
                        prompt_parts.push(
                            (*pick(&mut rng, &["less rubato", "steady tempo", "strict pulse"]))
                                .to_string(),
                        );
                    }
                }
                1 => {
                    if rng.gen_range(2) == 0 {
                        push_ms += 10;
                        prompt_parts.push(
                            (*pick(&mut rng, &["laid back", "behind the beat", "relaxed pocket"]))
                                .to_string(),
                        );
                    } else {
                        push_ms -= 10;
                        prompt_parts.push(
                            (*pick(&mut rng, &["pushing ahead", "ahead of the beat", "urgent drive"]))
                                .to_string(),
                        );
                    }
                }
                2 => {
                    if rng.gen_range(2) == 0 {
                        chord_roll_ms += 12;
                        prompt_parts.push(
                            (*pick(&mut rng, &["rolled chords", "gentle chord roll", "arpeggiated chords"]))
                                .to_string(),
                        );
                    } else {
                        chord_roll_ms = 0;
                        prompt_parts.push(
                            (*pick(&mut rng, &["block chords", "no chord roll", "tight chords"]))
                                .to_string(),
                        );
                    }
                }
                3 => {
                    if rng.gen_range(2) == 0 {
                        legato += 0.10;
                        prompt_parts.push(
                            (*pick(&mut rng, &["singing legato", "smooth connected notes", "extra legato"]))
                                .to_string(),
                        );
                    } else {
                        legato -= 0.18;
                        prompt_parts.push(
                            (*pick(&mut rng, &["crisp staccato", "short detached notes", "spiccato feel"]))
                                .to_string(),
                        );
                    }
                }
                4 => {
                    if rng.gen_range(2) == 0 {
                        rit_end += 0.10;
                        prompt_parts.push(
                            (*pick(&mut rng, &["slow down at the end", "big ritardando", "gentle rit at end"]))
                                .to_string(),
                        );
                    } else {
                        rit_end = 0.0;
                        prompt_parts.push(
                            (*pick(&mut rng, &["no ritardando", "keep tempo to the end"]))
                                .to_string(),
                        );
                    }
                }
                5 => {
                    if rng.gen_range(2) == 0 {
                        phrase_arch += 0.20;
                        prompt_parts.push(
                            (*pick(&mut rng, &["warm swell", "expressive dynamics", "big phrase arch"]))
                                .to_string(),
                        );
                    } else {
                        phrase_arch -= 0.20;
                        prompt_parts.push(
                            (*pick(&mut rng, &["even dynamics", "flat velocity", "subtle dynamics"]))
                                .to_string(),
                        );
                    }
                }
                6 => {
                    if rng.gen_range(2) == 0 {
                        breath_ms += 24;
                        prompt_parts.push(
                            (*pick(&mut rng, &["breathe between phrases", "clear phrase breaths"]))
                                .to_string(),
                        );
                    } else {
                        breath_ms = 0;
                        prompt_parts.push((*pick(&mut rng, &["continuous phrasing", "no breath gaps"])).to_string());
                    }
                }
                7 => {
                    if rng.gen_range(2) == 0 {
                        jitter_ms += 4;
                        prompt_parts.push(
                            (*pick(&mut rng, &["loose human feel", "imperfect live timing"]))
                                .to_string(),
                        );
                    } else {
                        jitter_ms = (jitter_ms - 4).max(2);
                        prompt_parts.push(
                            (*pick(&mut rng, &["tight timing", "subtle humanize", "clean pocket"]))
                                .to_string(),
                        );
                    }
                }
                _ => {
                    if rng.gen_range(2) == 0 {
                        accent += 0.20;
                        prompt_parts.push(
                            (*pick(&mut rng, &["strong downbeats", "accented beats"]))
                                .to_string(),
                        );
                    } else {
                        accent -= 0.15;
                        prompt_parts.push(
                            (*pick(&mut rng, &["soft accents", "floating meter"]))
                                .to_string(),
                        );
                    }
                }
            }
        }

        let joiner = *pick(&mut rng, &[", ", " with ", " and "]);
        let body = prompt_parts.join(joiner);
        let prompt = match ctx_header {
            Some(h) => format!("{}{}", h, body),
            None => body,
        };

        let rubato = q05(rubato, 0.0, 1.0);
        let tempo_drift = q02(tempo_drift, 0.0, 0.14);
        let phrase_arch = q05(phrase_arch, 0.0, 1.0);
        let push_ms = q2_int(push_ms, -24, 24);
        let chord_roll_ms = q2_int(chord_roll_ms, 0, 44);
        let accent = q05(accent, 0.0, 1.0);
        let legato = q02(legato, 0.50, 1.14);
        let breath_ms = q2_int(breath_ms, 0, 80);
        let jitter_ms = q2_int(jitter_ms, 0, 16);
        let rit_end = q02(rit_end, 0.0, 0.28);

        let json = format!(
            r#"{{"style":"{}","rubato":{:.2},"tempo_drift":{:.2},"phrase_arch":{:.2},"push_ms":{},"chord_roll_ms":{},"accent":{:.2},"legato":{:.2},"breath_ms":{},"jitter_ms":{},"rit_end":{:.2}}}"#,
            arch.style,
            rubato,
            tempo_drift,
            phrase_arch,
            push_ms,
            chord_roll_ms,
            accent,
            legato,
            breath_ms,
            jitter_ms,
            rit_end
        );
        pairs.push((prompt, json));
    }

    pairs
}
