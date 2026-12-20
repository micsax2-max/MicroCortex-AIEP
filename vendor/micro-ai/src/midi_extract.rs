//! Zero-dependency Standard MIDI File (SMF) parser and expressive performance analyzer.
//!
//! Scans live Disklavier / human MIDI recordings (such as the Yamaha Piano-e-Competition
//! dataset), measures real human rubato, tempo drift, chord roll, phrase-arch dynamics,
//! voice-leading accents, legato, phrase breaths, micro-timing jitter, and final ritardando,
//! and emits `(prompt, aiep_conductor_json)` pairs for `micro-ai` training.

use std::fs;
use std::path::{Path, PathBuf};

use crate::rng::Rng;

#[derive(Clone, Copy, Debug)]
struct PerfNote {
    start_ms: f64,
    end_ms: f64,
    pitch: u8,
    vel: u8,
}

#[derive(Clone, Copy, Debug)]
struct RawEvent {
    tick: u64,
    kind: RawKind,
}

#[derive(Clone, Copy, Debug)]
enum RawKind {
    NoteOn { ch: u8, pitch: u8, vel: u8 },
    NoteOff { ch: u8, pitch: u8 },
    Tempo { us_per_quarter: u32 },
}

fn read_u16_be(b: &[u8], pos: &mut usize) -> Option<u16> {
    if *pos + 2 > b.len() {
        return None;
    }
    let v = u16::from_be_bytes([b[*pos], b[*pos + 1]]);
    *pos += 2;
    Some(v)
}

fn read_u32_be(b: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos + 4 > b.len() {
        return None;
    }
    let v = u32::from_be_bytes([b[*pos], b[*pos + 1], b[*pos + 2], b[*pos + 3]]);
    *pos += 4;
    Some(v)
}

fn read_vlq(b: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    for _ in 0..4 {
        if *pos >= b.len() {
            return None;
        }
        let byte = b[*pos];
        *pos += 1;
        val = (val << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some(val);
        }
    }
    Some(val)
}

/// Parse a Standard MIDI File (Format 0 or 1) into real-time [`PerfNote`]s in milliseconds.
fn parse_smf_notes(bytes: &[u8]) -> Option<Vec<PerfNote>> {
    if bytes.len() < 14 || &bytes[0..4] != b"MThd" {
        return None;
    }
    let mut pos = 4usize;
    let hdr_len = read_u32_be(bytes, &mut pos)? as usize;
    if hdr_len < 6 || pos + hdr_len > bytes.len() {
        return None;
    }
    let _fmt = read_u16_be(bytes, &mut pos)?;
    let ntrks = read_u16_be(bytes, &mut pos)? as usize;
    let division = read_u16_be(bytes, &mut pos)?;
    pos = 8 + hdr_len;

    // Ticks per quarter note (if top bit is set, SMPTE timecode)
    let smpte_ms_per_tick: Option<f64> = if division & 0x8000 != 0 {
        let neg_fps = ((division >> 8) as i8).unsigned_abs() as f64;
        let tpf = (division & 0xFF).max(1) as f64;
        Some(1000.0 / (neg_fps.max(1.0) * tpf))
    } else {
        None
    };
    let ppq = (division & 0x7FFF).max(1) as f64;

    let mut events: Vec<RawEvent> = Vec::new();
    for _ in 0..ntrks {
        if pos + 8 > bytes.len() {
            break;
        }
        if &bytes[pos..pos + 4] != b"MTrk" {
            break;
        }
        pos += 4;
        let trk_len = read_u32_be(bytes, &mut pos)? as usize;
        let trk_end = (pos + trk_len).min(bytes.len());
        let mut tick = 0u64;
        let mut running_status = 0u8;

        while pos < trk_end {
            let delta = match read_vlq(bytes, &mut pos) {
                Some(d) => d,
                None => break,
            };
            tick = tick.saturating_add(delta);
            if pos >= trk_end {
                break;
            }
            let status_byte = bytes[pos];
            let status = if status_byte & 0x80 != 0 {
                pos += 1;
                if status_byte < 0xF0 {
                    running_status = status_byte;
                }
                status_byte
            } else {
                if running_status == 0 {
                    break;
                }
                running_status
            };

            match status & 0xF0 {
                0x80 => {
                    if pos + 2 > trk_end {
                        break;
                    }
                    let pitch = bytes[pos] & 0x7F;
                    pos += 2;
                    events.push(RawEvent {
                        tick,
                        kind: RawKind::NoteOff {
                            ch: status & 0x0F,
                            pitch,
                        },
                    });
                }
                0x90 => {
                    if pos + 2 > trk_end {
                        break;
                    }
                    let pitch = bytes[pos] & 0x7F;
                    let vel = bytes[pos + 1] & 0x7F;
                    pos += 2;
                    let kind = if vel == 0 {
                        RawKind::NoteOff {
                            ch: status & 0x0F,
                            pitch,
                        }
                    } else {
                        RawKind::NoteOn {
                            ch: status & 0x0F,
                            pitch,
                            vel,
                        }
                    };
                    events.push(RawEvent { tick, kind });
                }
                0xA0 | 0xB0 | 0xE0 => {
                    if pos + 2 > trk_end {
                        break;
                    }
                    pos += 2;
                }
                0xC0 | 0xD0 => {
                    if pos + 1 > trk_end {
                        break;
                    }
                    pos += 1;
                }
                0xF0 => {
                    if status == 0xFF {
                        if pos >= trk_end {
                            break;
                        }
                        let meta_type = bytes[pos];
                        pos += 1;
                        let len = match read_vlq(bytes, &mut pos) {
                            Some(l) => l as usize,
                            None => break,
                        };
                        if pos + len > trk_end {
                            break;
                        }
                        if meta_type == 0x51 && len == 3 {
                            let us = ((bytes[pos] as u32) << 16)
                                | ((bytes[pos + 1] as u32) << 8)
                                | (bytes[pos + 2] as u32);
                            if us > 0 {
                                events.push(RawEvent {
                                    tick,
                                    kind: RawKind::Tempo { us_per_quarter: us },
                                });
                            }
                        }
                        pos += len;
                    } else if status == 0xF0 || status == 0xF7 {
                        let len = match read_vlq(bytes, &mut pos) {
                            Some(l) => l as usize,
                            None => break,
                        };
                        pos = (pos + len).min(trk_end);
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        pos = trk_end;
    }

    events.sort_by_key(|e| e.tick);

    // Convert ticks -> milliseconds and pair NoteOn with NoteOff
    let mut cur_tick = 0u64;
    let mut cur_ms = 0.0f64;
    let mut us_per_quarter = 500_000.0f64; // default 120 BPM
    let mut active: Vec<Option<(f64, u8)>> = vec![None; 16 * 128];
    let mut notes: Vec<PerfNote> = Vec::new();

    for ev in events {
        let dt = ev.tick.saturating_sub(cur_tick) as f64;
        if dt > 0.0 {
            let dms = match smpte_ms_per_tick {
                Some(mpt) => dt * mpt,
                None => dt * (us_per_quarter / 1000.0) / ppq,
            };
            cur_ms += dms;
            cur_tick = ev.tick;
        }
        match ev.kind {
            RawKind::Tempo { us_per_quarter: us } => {
                us_per_quarter = us as f64;
            }
            RawKind::NoteOn { ch, pitch, vel } => {
                let slot = (ch as usize) * 128 + (pitch as usize);
                if let Some((s_ms, prev_vel)) = active[slot].take() {
                    if cur_ms > s_ms + 5.0 {
                        notes.push(PerfNote {
                            start_ms: s_ms,
                            end_ms: cur_ms,
                            pitch,
                            vel: prev_vel,
                        });
                    }
                }
                active[slot] = Some((cur_ms, vel));
            }
            RawKind::NoteOff { ch, pitch } => {
                let slot = (ch as usize) * 128 + (pitch as usize);
                if let Some((s_ms, vel)) = active[slot].take() {
                    let end = cur_ms.max(s_ms + 15.0);
                    notes.push(PerfNote {
                        start_ms: s_ms,
                        end_ms: end,
                        pitch,
                        vel,
                    });
                }
            }
        }
    }

    notes.sort_by(|a, b| {
        a.start_ms
            .partial_cmp(&b.start_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.pitch.cmp(&b.pitch))
    });
    Some(notes)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn q05(v: f32, lo: f32, hi: f32) -> f32 {
    let c = v.clamp(lo, hi);
    (c * 20.0).round() / 20.0
}

fn q02(v: f32, lo: f32, hi: f32) -> f32 {
    let c = v.clamp(lo, hi);
    (c * 50.0).round() / 50.0
}

fn q2_int(v: i32, lo: i32, hi: i32) -> i32 {
    let c = v.clamp(lo, hi);
    ((c as f32 / 2.0).round() as i32) * 2
}

fn nearest_bpm_bucket(bpm: f64) -> u32 {
    const BUCKETS: [u32; 8] = [60, 72, 84, 96, 108, 120, 132, 148];
    let mut best = 96u32;
    let mut best_d = f64::MAX;
    for b in BUCKETS {
        let d = (b as f64 - bpm).abs();
        if d < best_d {
            best_d = d;
            best = b;
        }
    }
    best
}

fn pick<'a, T>(rng: &mut Rng, slice: &'a [T]) -> &'a T {
    &slice[rng.gen_range(slice.len())]
}

/// Analyze a 15–30s excerpt of real human piano notes and emit a `(prompt, aiep_json)` pair.
fn analyze_excerpt(notes: &[PerfNote], rng: &mut Rng) -> Option<(String, String)> {
    if notes.len() < 36 {
        return None;
    }
    let t0 = notes[0].start_ms;
    let t1 = notes.last()?.start_ms;
    let total_span = t1 - t0;
    if total_span < 6_000.0 {
        return None;
    }

    // 1. Group simultaneous notes (within 55 ms) into chords / onset events
    let mut chord_spreads: Vec<f64> = Vec::new();
    let mut onset_times: Vec<f64> = Vec::new();
    let mut onset_durs: Vec<f64> = Vec::new();
    let mut voice_lead_diffs: Vec<f64> = Vec::new();
    let mut i = 0;
    while i < notes.len() {
        let base = notes[i].start_ms;
        let mut j = i + 1;
        while j < notes.len() && notes[j].start_ms - base <= 55.0 {
            j += 1;
        }
        let sz = j - i;
        if sz >= 2 {
            let spread = notes[j - 1].start_ms - base;
            if spread >= 2.0 {
                chord_spreads.push(spread);
            }
            // Voice leading: top pitch velocity minus mean of lower notes
            let mut max_p = 0u8;
            let mut top_v = 0.0f64;
            let mut sum_v = 0.0f64;
            for n in &notes[i..j] {
                sum_v += n.vel as f64;
                if n.pitch >= max_p {
                    max_p = n.pitch;
                    top_v = n.vel as f64;
                }
            }
            let mean_other = (sum_v - top_v) / (sz - 1) as f64;
            voice_lead_diffs.push((top_v - mean_other).max(0.0));
        }
        let mean_t = notes[i..j].iter().map(|n| n.start_ms).sum::<f64>() / sz as f64;
        let max_dur = notes[i..j]
            .iter()
            .map(|n| (n.end_ms - n.start_ms).max(15.0))
            .fold(15.0f64, f64::max);
        onset_times.push(mean_t);
        onset_durs.push(max_dur);
        i = j;
    }

    if onset_times.len() < 16 {
        return None;
    }

    // 2. Inter-onset intervals (IOIs) -> estimated BPM, rubato, jitter, breaths, final ritardando
    let mut iois: Vec<f64> = Vec::new();
    let mut legato_ratios: Vec<f64> = Vec::new();
    let mut breaths: Vec<f64> = Vec::new();
    for k in 0..onset_times.len() - 1 {
        let ioi = onset_times[k + 1] - onset_times[k];
        if ioi >= 65.0 && ioi <= 1800.0 {
            iois.push(ioi);
            let ratio = (onset_durs[k] / ioi).clamp(0.35, 1.30);
            legato_ratios.push(ratio);
        } else if ioi > 550.0 && ioi <= 3000.0 {
            breaths.push((ioi - onset_durs[k]).clamp(0.0, 400.0));
        }
    }
    if iois.len() < 12 {
        return None;
    }

    let mut iois_sorted = iois.clone();
    iois_sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let med_ioi = percentile(&iois_sorted, 0.50).max(80.0);

    // Map median IOI to musical BPM in [60, 152]
    let mut est_bpm = 60_000.0 / med_ioi;
    while est_bpm > 156.0 {
        est_bpm *= 0.5;
    }
    while est_bpm < 56.0 {
        est_bpm *= 2.0;
    }

    // Rubato & tempo drift from IOI IQR / median
    let p25 = percentile(&iois_sorted, 0.25);
    let p75 = percentile(&iois_sorted, 0.75);
    let iqr_ratio = ((p75 - p25) / med_ioi).clamp(0.05, 1.4);
    let rubato = q05(((iqr_ratio - 0.12) * 0.85) as f32, 0.05, 0.85);
    let tempo_drift = q02((rubato * 0.12).max(0.02), 0.02, 0.14);

    // Final ritardando: compare tail 20% IOIs against middle 50% IOIs
    let n_ioi = iois.len();
    let mid_start = n_ioi / 4;
    let mid_end = (n_ioi * 3) / 4;
    let tail_start = (n_ioi * 4) / 5;
    let mut mid_slice = iois[mid_start..mid_end.max(mid_start + 1)].to_vec();
    let mut tail_slice = iois[tail_start..].to_vec();
    mid_slice.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    tail_slice.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid_med = percentile(&mid_slice, 0.50).max(60.0);
    let tail_med = percentile(&tail_slice, 0.50).max(60.0);
    let rit_raw = ((tail_med / mid_med) - 1.0).clamp(0.0, 0.45);
    let rit_end = q02((rit_raw * 0.65) as f32, 0.0, 0.28);

    // Human micro-timing jitter from consecutive IOI differences
    let mut diffs: Vec<f64> = iois
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .filter(|&d| d < med_ioi * 0.6)
        .collect();
    diffs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let med_diff = percentile(&diffs, 0.50);
    let jitter_ms = q2_int((med_diff * 0.18).round() as i32, 2, 16);

    // Chord roll
    chord_spreads.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let chord_roll_ms = if chord_spreads.is_empty() {
        q2_int(10, 0, 44)
    } else {
        q2_int(percentile(&chord_spreads, 0.55).round() as i32, 0, 44)
    };

    // Dynamics: phrase arch & accent
    let mut vels: Vec<f64> = notes.iter().map(|n| n.vel as f64).collect();
    vels.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let vel_spread = percentile(&vels, 0.90) - percentile(&vels, 0.20);
    let phrase_arch = q05((vel_spread / 58.0) as f32, 0.15, 0.95);

    voice_lead_diffs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let vl_med = percentile(&voice_lead_diffs, 0.55);
    let accent = q05(((vl_med / 26.0) + 0.25) as f32, 0.20, 0.90);

    // Legato & breath
    legato_ratios.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let legato = q02(percentile(&legato_ratios, 0.55) as f32, 0.56, 1.14);

    breaths.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let breath_ms = if breaths.is_empty() {
        q2_int((rubato * 45.0).round() as i32, 12, 76)
    } else {
        q2_int((percentile(&breaths, 0.50) * 0.28).round() as i32, 10, 76)
    };

    // Classify measured performance into the closest conducting archetype + pocket
    let (style, base_prompts, push_ms): (&str, &[&str], i32) = if est_bpm <= 78.0 && rubato >= 0.45 {
        (
            "ballad_intimate",
            &[
                "intimate slow ballad",
                "expressive concert piano ballad",
                "gentle tender live piano",
                "slow heartfelt solo piano",
            ],
            8,
        )
    } else if rubato >= 0.50 && phrase_arch >= 0.55 {
        (
            "romantic_rubato",
            &[
                "romantic rubato",
                "chopin style expressive rubato",
                "passionate live concert piano",
                "sweeping romantic performance",
            ],
            4,
        )
    } else if est_bpm >= 126.0 && rubato <= 0.35 && legato <= 0.92 {
        (
            "virtuoso_urgent",
            &[
                "urgent virtuoso solo",
                "energetic concert piano solo",
                "driving passionate tempo",
                "forward leaning concert solo",
            ],
            -6,
        )
    } else if legato <= 0.80 && rubato <= 0.25 {
        (
            "baroque_crisp",
            &[
                "baroque crisp bach",
                "clean baroque counterpoint",
                "articulate crisp piano",
                "steady baroque pulse",
            ],
            -2,
        )
    } else if rubato <= 0.35 && phrase_arch <= 0.60 {
        (
            "classical_poise",
            &[
                "classical mozart poise",
                "balanced classical performance",
                "elegant classical phrasing",
                "refined live classical piano",
            ],
            0,
        )
    } else {
        (
            "solo_piano",
            &[
                "intimate solo piano",
                "live concert pianist",
                "natural piano touch",
                "human grand piano feel",
            ],
            4,
        )
    };

    let push_ms = q2_int(push_ms, -24, 24);
    let bpm_bucket = nearest_bpm_bucket(est_bpm);

    // Build descriptive natural-language prompt matching measured qualities
    let mut parts: Vec<&str> = vec![*pick(rng, base_prompts)];
    if rubato >= 0.60 && rng.gen_range(2) == 0 {
        parts.push(*pick(rng, &["heavy rubato", "free tempo breathing"]));
    }
    if chord_roll_ms >= 22 && rng.gen_range(2) == 0 {
        parts.push(*pick(rng, &["rolled chords", "gentle chord roll"]));
    }
    if rit_end >= 0.14 && rng.gen_range(2) == 0 {
        parts.push(*pick(rng, &["slow down at the end", "gentle rit at end"]));
    }
    if legato >= 1.04 && rng.gen_range(2) == 0 {
        parts.push(*pick(rng, &["singing legato", "smooth connected notes"]));
    } else if legato <= 0.76 && rng.gen_range(2) == 0 {
        parts.push(*pick(rng, &["crisp staccato", "short detached notes"]));
    }
    if phrase_arch >= 0.70 && rng.gen_range(2) == 0 {
        parts.push(*pick(rng, &["warm swell", "expressive dynamics"]));
    }

    let joiner = *pick(rng, &[", ", " with ", " and "]);
    let body = parts.join(joiner);
    let prompt = if rng.gen_range(10) < 7 {
        format!("inst=piano bpm={} | {}", bpm_bucket, body)
    } else {
        body
    };

    let json = format!(
        r#"{{"style":"{}","rubato":{:.2},"tempo_drift":{:.2},"phrase_arch":{:.2},"push_ms":{},"chord_roll_ms":{},"accent":{:.2},"legato":{:.2},"breath_ms":{},"jitter_ms":{},"rit_end":{:.2}}}"#,
        style,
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
    Some((prompt, json))
}

fn collect_midi_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_midi_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi") {
                out.push(p);
            }
        }
    }
}

/// Summary stats from scanning a directory of live MIDI performances.
pub struct ExtractStats {
    pub files_scanned: usize,
    pub files_parsed: usize,
    pub excerpts_extracted: usize,
}

/// Scan `dir` recursively for `.mid`/`.midi` files, slice each into expressive passages,
/// and return `(prompt, aiep_json)` pairs grounded in real human performance data.
pub fn extract_midi_dataset(
    dir: &Path,
    max_excerpts: usize,
    seed: u64,
) -> (Vec<(String, String)>, ExtractStats) {
    let mut files = Vec::new();
    collect_midi_files(dir, &mut files);
    files.sort();

    let mut rng = Rng::new(seed);
    let mut pairs = Vec::new();
    let mut parsed_count = 0usize;

    // Shuffle file order deterministically so train/val splits span all competition years
    for i in (1..files.len()).rev() {
        let j = rng.gen_range(i + 1);
        files.swap(i, j);
    }

    for path in &files {
        if pairs.len() >= max_excerpts {
            break;
        }
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let notes = match parse_smf_notes(&bytes) {
            Some(n) if n.len() >= 36 => n,
            _ => continue,
        };
        parsed_count += 1;

        // Slice into ~22-second windows (up to 5 excerpts per recording)
        let start_ms = notes[0].start_ms;
        let end_ms = notes.last().map(|n| n.start_ms).unwrap_or(start_ms);
        let dur_ms = end_ms - start_ms;
        let window_ms = 22_000.0;
        let n_win = ((dur_ms / window_ms).ceil() as usize).clamp(1, 5);
        for w in 0..n_win {
            if pairs.len() >= max_excerpts {
                break;
            }
            let w0 = start_ms + (w as f64) * (dur_ms / n_win as f64);
            let w1 = w0 + window_ms;
            let slice: Vec<PerfNote> = notes
                .iter()
                .copied()
                .filter(|n| n.start_ms >= w0 && n.start_ms <= w1)
                .collect();
            if let Some(pair) = analyze_excerpt(&slice, &mut rng) {
                pairs.push(pair);
            }
        }
    }

    let stats = ExtractStats {
        files_scanned: files.len(),
        files_parsed: parsed_count,
        excerpts_extracted: pairs.len(),
    };
    (pairs, stats)
}
