//! Zero-dependency Live Solo-Violin Audio Performance Analyzer (`extract-violin-audio`).
//!
//! Scans solo violin WAV recordings (16/24/32-bit PCM or 32-bit IEEE float),
//! runs frame-by-frame YIN pitch tracking + RMS/transient envelope analysis,
//! segments individual notes & phrases, and measures real human violin technique:
//! - Articulation (`legato`, `expressive_vib`, `sustain_vib`, `crescendo`, `staccato`,
//!   `marcato`, `pizzicato`, `trill_half`, `slide_octave_down`)
//! - Vibrato depth (cents), rate (Hz), and onset delay (s)
//! - Portamento glide duration (ms)
//! - 3-point bowing expression swell curve `[e0, e1, e2]`
//! - Bow attack & release shaping (`atk`, `rel`), sample slice (`ss`, `se`), and rubato (ms)
//!
//! Emits `(note_context_prompt, violin_performance_json)` pairs in the exact schema
//! expected by `violin-engine`'s embedded `micro-ai` Technical Violinist model.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::rng::Rng;

#[derive(Clone, Debug, Default)]
pub struct AudioExtractStats {
    pub files_scanned: usize,
    pub files_parsed: usize,
    pub notes_extracted: usize,
    pub phrases_extracted: usize,
}

#[derive(Clone, Debug)]
struct FrameFeature {
    time_s: f64,
    rms: f32,
    midi_f: Option<f32>,
    clarity: f32,
}

#[derive(Clone, Debug)]
struct ExtractedNote {
    start_s: f64,
    end_s: f64,
    midi: i32,
    vel: f32,
    art: &'static str,
    bow: &'static str,
    expr: [f32; 3],
    vib_cents: i32,
    vib_rate: f32,
    vib_delay: f32,
    porta_ms: i32,
    atk_ms: i32,
    rel_ms: i32,
    rubato_ms: i32,
    ss: f32,
    se: f32,
}

/// Recursively scan `dir` (or a single WAV file) and extract `(prompt, json)` pairs.
pub fn extract_violin_audio_dataset(
    path: &Path,
    style_override: Option<&str>,
    max_pairs: usize,
    seed: u64,
) -> (Vec<(String, String)>, AudioExtractStats) {
    let mut wav_files = Vec::new();
    collect_wav_files(path, &mut wav_files);
    wav_files.sort();

    let mut rng = Rng::new(seed);
    let mut stats = AudioExtractStats {
        files_scanned: wav_files.len(),
        ..Default::default()
    };
    let mut pairs = Vec::new();

    for wav_path in &wav_files {
        if pairs.len() >= max_pairs {
            break;
        }
        let Ok((samples, sr)) = read_wav_mono(wav_path) else {
            continue;
        };
        if samples.len() < sr as usize / 2 {
            continue;
        }
        stats.files_parsed += 1;

        let style = style_override
            .map(|s| s.to_string())
            .unwrap_or_else(|| infer_style_from_filename(wav_path));

        let frames = analyze_frames(&samples, sr);
        let raw_notes = segment_notes(&frames);
        if raw_notes.len() < 2 {
            continue;
        }

        let phrases = split_into_phrases(&raw_notes);
        let bpm = estimate_bpm(&raw_notes);
        let bpm_bucket = ((bpm.round() as i32 + 4) / 8) * 8;

        for phrase in phrases {
            if phrase.len() < 2 {
                continue;
            }
            stats.phrases_extracted += 1;
            let p_start = phrase.first().unwrap().start_s;
            let p_end = phrase.last().unwrap().end_s;
            let p_span = (p_end - p_start).max(0.25);
            let beat_s = 60.0 / bpm.max(40.0);

            let mut prev_art = "none";

            for (i, n) in phrase.iter().enumerate() {
                if pairs.len() >= max_pairs {
                    break;
                }
                let pos = ((n.start_s - p_start) / p_span).clamp(0.0, 1.0) as f32;
                let prev_iv = if i > 0 {
                    Some(n.midi - phrase[i - 1].midi)
                } else {
                    None
                };
                let next_iv = if i + 1 < phrase.len() {
                    Some(phrase[i + 1].midi - n.midi)
                } else {
                    None
                };
                let dur_beats = quantize_duration(((n.end_s - n.start_s) / beat_s) as f32);
                let reg = match n.midi {
                    ..=61 => "g_str",
                    62..=68 => "d_str",
                    69..=75 => "a_str",
                    _ => "e_str",
                };
                let beat_pos = ((n.start_s - p_start) / beat_s).rem_euclid(4.0);
                let beat_str = if (beat_pos - 0.0).abs() < 0.2 || (beat_pos - 2.0).abs() < 0.2 {
                    "strong"
                } else if (beat_pos - 1.0).abs() < 0.2 || (beat_pos - 3.0).abs() < 0.2 {
                    "mid"
                } else {
                    "weak"
                };

                let prompt = format!(
                    "style:{} bpm:{} pos:{:.1} prev:{} next:{} dur:{:.2} reg:{} beat:{} pa:{}",
                    style,
                    bpm_bucket,
                    pos,
                    fmt_interval(prev_iv),
                    fmt_interval(next_iv),
                    dur_beats,
                    reg,
                    beat_str,
                    prev_art
                );

                let json = format!(
                    r#"{{"art":"{}","bow":"{}","vel":{:.2},"expr":[{:.2},{:.2},{:.2}],"vib":{},"vr":{:.1},"vd":{:.2},"porta":{},"atk":{},"rel":{},"rubato":{},"ss":{:.2},"se":{:.2}}}"#,
                    n.art,
                    n.bow,
                    n.vel,
                    n.expr[0],
                    n.expr[1],
                    n.expr[2],
                    n.vib_cents,
                    n.vib_rate,
                    n.vib_delay,
                    n.porta_ms,
                    n.atk_ms,
                    n.rel_ms,
                    n.rubato_ms,
                    n.ss,
                    n.se
                );

                prev_art = n.art;
                pairs.push((prompt, json));
                stats.notes_extracted += 1;
            }
        }
    }

    // Deterministic shuffle
    for i in (1..pairs.len()).rev() {
        let j = rng.gen_range(i + 1);
        pairs.swap(i, j);
    }

    (pairs, stats)
}

fn collect_wav_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("wav"))
            == Some(true)
        {
            out.push(path.to_path_buf());
        }
        return;
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                collect_wav_files(&p, out);
            } else if p
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("wav"))
                == Some(true)
            {
                out.push(p);
            }
        }
    }
}

fn infer_style_from_filename(path: &Path) -> String {
    let lower = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if lower.contains("bach") || lower.contains("baroque") || lower.contains("partita") || lower.contains("sonata") {
        "baroque".into()
    } else if lower.contains("paganini") || lower.contains("caprice") || lower.contains("virtuoso") {
        "virtuoso".into()
    } else if lower.contains("mozart") || lower.contains("haydn") || lower.contains("classical") {
        "classical".into()
    } else if lower.contains("folk") || lower.contains("fiddle") || lower.contains("celtic") {
        "folk".into()
    } else if lower.contains("pizz") {
        "pizzicato".into()
    } else if lower.contains("tragic") || lower.contains("elegy") || lower.contains("adagio") {
        "tragic".into()
    } else {
        "romantic".into()
    }
}

/// Zero-dependency RIFF/WAVE mono decoder (16/24/32-bit PCM & 32-bit IEEE float).
pub fn read_wav_mono(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).map_err(|e| e.to_string())?;

    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }

    let mut pos = 12usize;
    let mut fmt_tag = 0u16;
    let mut channels = 0u16;
    let mut sr = 0u32;
    let mut bits = 0u16;
    let mut pcm: Option<&[u8]> = None;

    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let sz = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        pos += 8;
        let end = pos.saturating_add(sz).min(data.len());
        let chunk = &data[pos..end];
        if id == b"fmt " && chunk.len() >= 16 {
            fmt_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
            channels = u16::from_le_bytes([chunk[2], chunk[3]]);
            sr = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            bits = u16::from_le_bytes([chunk[14], chunk[15]]);
        } else if id == b"data" {
            pcm = Some(chunk);
        }
        pos = end + (sz & 1);
    }

    let pcm = pcm.ok_or("missing data chunk")?;
    if channels == 0 || sr == 0 || bits == 0 {
        return Err("invalid fmt chunk".into());
    }
    let bps = (bits / 8) as usize;
    let fb = bps * channels as usize;
    let n = pcm.len() / fb;
    let mut mono = Vec::with_capacity(n);

    for i in 0..n {
        let base = i * fb;
        let mut sum = 0.0f32;
        for c in 0..channels as usize {
            let off = base + c * bps;
            let s = match (fmt_tag, bits) {
                (1, 16) => i16::from_le_bytes([pcm[off], pcm[off + 1]]) as f32 / 32768.0,
                (1, 24) => {
                    let raw = (pcm[off] as i32)
                        | ((pcm[off + 1] as i32) << 8)
                        | ((pcm[off + 2] as i32) << 16);
                    ((raw << 8) >> 8) as f32 / 8_388_608.0
                }
                (1, 32) => {
                    (i32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], pcm[off + 3]]) as f64
                        / 2_147_483_648.0) as f32
                }
                (3, 32) => f32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], pcm[off + 3]]),
                _ => return Err(format!("unsupported WAV fmt={fmt_tag}, bits={bits}")),
            };
            sum += s;
        }
        mono.push(sum / channels as f32);
    }

    Ok((mono, sr))
}

/// Frame-by-frame (10 ms hop) RMS + YIN pitch tracking over the violin range (185 Hz .. 2700 Hz).
fn analyze_frames(samples: &[f32], sr: u32) -> Vec<FrameFeature> {
    let hop = ((sr as f64) * 0.010).round() as usize; // 10 ms hop
    let win = ((sr as f64) * 0.032).round() as usize; // 32 ms analysis window
    let tau_min = ((sr as f64) / 2700.0).floor().max(8.0) as usize;
    let tau_max = ((sr as f64) / 185.0).ceil().min((win / 2) as f64) as usize;

    let mut out = Vec::with_capacity(samples.len() / hop.max(1) + 1);
    let mut pos = 0usize;
    let mut diff_buf = vec![0.0f32; tau_max + 1];
    let mut cmnd_buf = vec![0.0f32; tau_max + 1];

    while pos + win <= samples.len() {
        let seg = &samples[pos..pos + win];
        let mut sum_sq = 0.0f32;
        for &x in seg {
            sum_sq += x * x;
        }
        let rms = (sum_sq / seg.len() as f32).sqrt();

        let (f0_hz, clarity) = if rms > 0.008 {
            yin_frame(seg, sr, tau_min, tau_max, &mut diff_buf, &mut cmnd_buf)
        } else {
            (None, 0.0)
        };

        let midi_f = f0_hz.map(|f| 69.0 + 12.0 * (f / 440.0).log2());
        out.push(FrameFeature {
            time_s: pos as f64 / sr as f64,
            rms,
            midi_f,
            clarity,
        });
        pos += hop;
    }
    out
}

fn yin_frame(
    seg: &[f32],
    sr: u32,
    tau_min: usize,
    tau_max: usize,
    diff: &mut [f32],
    cmnd: &mut [f32],
) -> (Option<f32>, f32) {
    let w = (seg.len() - tau_max).min(600);
    diff[0] = 0.0;
    cmnd[0] = 1.0;

    let mut running_sum = 0.0f32;
    for tau in 1..=tau_max {
        let mut acc = 0.0f32;
        let mut j = 0usize;
        while j < w {
            let d = seg[j] - seg[j + tau];
            acc += d * d;
            j += 2;
        }
        diff[tau] = acc;
        running_sum += acc;
        cmnd[tau] = if running_sum > 1e-9 {
            acc * tau as f32 / running_sum
        } else {
            1.0
        };
    }

    // First local minimum below threshold 0.16 (standard YIN)
    let mut best_tau: Option<usize> = None;
    let mut tau = tau_min;
    while tau < tau_max {
        if cmnd[tau] < 0.16 {
            while tau + 1 < tau_max && cmnd[tau + 1] < cmnd[tau] {
                tau += 1;
            }
            best_tau = Some(tau);
            break;
        }
        tau += 1;
    }

    // Fallback: global minimum if still reasonably periodic (< 0.25)
    let tau_idx = match best_tau {
        Some(t) => t,
        None => {
            let mut min_t = tau_min;
            let mut min_v = cmnd[tau_min];
            for t in tau_min..=tau_max {
                if cmnd[t] < min_v {
                    min_v = cmnd[t];
                    min_t = t;
                }
            }
            if min_v < 0.25 {
                min_t
            } else {
                return (None, 1.0 - min_v.clamp(0.0, 1.0));
            }
        }
    };

    let clarity = (1.0 - cmnd[tau_idx]).clamp(0.0, 1.0);
    let mut refined = tau_idx as f32;
    if tau_idx > 1 && tau_idx + 1 <= tau_max {
        let y0 = cmnd[tau_idx - 1];
        let y1 = cmnd[tau_idx];
        let y2 = cmnd[tau_idx + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-7 {
            refined += 0.5 * (y0 - y2) / denom;
        }
    }
    let f0 = sr as f32 / refined.max(1.0);
    if (185.0..=2700.0).contains(&f0) {
        (Some(f0), clarity)
    } else {
        (None, clarity)
    }
}

/// Segment frame features into individual musical notes and extract technical violin parameters.
fn segment_notes(frames: &[FrameFeature]) -> Vec<ExtractedNote> {
    if frames.len() < 10 {
        return Vec::new();
    }

    let max_rms = frames.iter().map(|f| f.rms).fold(0.0f32, f32::max);
    if max_rms < 0.01 {
        return Vec::new();
    }
    let silence_thr = max_rms * 0.14;

    // Collect note segments based on silence boundaries, pitch jumps (> 0.72 semitones),
    // or strong re-articulation onsets (RMS jump > 2.2x after a clear dip).
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let mut cur_start: Option<usize> = None;
    let mut cur_pitch: Option<f32> = None;

    for i in 0..frames.len() {
        let f = &frames[i];
        let active = f.rms >= silence_thr && f.midi_f.is_some() && f.clarity >= 0.72;

        match (cur_start, active) {
            (None, true) => {
                cur_start = Some(i);
                cur_pitch = f.midi_f;
            }
            (Some(s), false) => {
                if i - s >= 6 {
                    segments.push((s, i));
                }
                cur_start = None;
                cur_pitch = None;
            }
            (Some(s), true) => {
                let m = f.midi_f.unwrap();
                let pitch_jump = cur_pitch.map(|cp| (m - cp).abs() > 0.75).unwrap_or(false);
                let re_onset = i >= s + 12
                    && i >= 3
                    && frames[i].rms > frames[i - 2].rms * 2.2
                    && frames[i - 2].rms < frames[i - 5.min(i)].rms * 0.65;

                if (pitch_jump && i - s >= 6) || re_onset {
                    // Confirm pitch jump persists at least 2 frames to avoid glitch splits
                    let persists = !pitch_jump
                        || (i + 1 < frames.len()
                            && frames[i + 1]
                                .midi_f
                                .map(|nm| (nm - m).abs() < 0.65)
                                .unwrap_or(false));
                    if persists {
                        segments.push((s, i));
                        cur_start = Some(i);
                        cur_pitch = Some(m);
                    }
                } else if let Some(cp) = cur_pitch {
                    // Slow EMA update of running pitch center
                    cur_pitch = Some(cp * 0.85 + m * 0.15);
                }
            }
            (None, false) => {}
        }
    }
    if let Some(s) = cur_start {
        if frames.len() - s >= 5 {
            segments.push((s, frames.len()));
        }
    }

    let mut notes = Vec::with_capacity(segments.len());
    for (seg_idx, &(s, e)) in segments.iter().enumerate() {
        let slice = &frames[s..e];
        let dur_s = (slice.last().unwrap().time_s - slice.first().unwrap().time_s).max(0.05);

        let mut pitches: Vec<f32> = slice.iter().filter_map(|f| f.midi_f).collect();
        if pitches.len() < 3 {
            continue;
        }
        pitches.sort_by(|a, b| a.total_cmp(b));
        let med_midi_f = pitches[pitches.len() / 2];
        let midi = med_midi_f.round() as i32;
        if !(55..=100).contains(&midi) {
            continue;
        }

        // Measure peak & 3-point expression curve [e0, e1, e2]
        let note_peak_rms = slice.iter().map(|f| f.rms).fold(1e-6f32, f32::max);
        if note_peak_rms < max_rms * 0.22 {
            continue;
        }
        let vel = (note_peak_rms / max_rms).powf(0.65).clamp(0.22, 0.98);

        let rms_at = |frac: f32| -> f32 {
            let idx = ((slice.len() - 1) as f32 * frac).round() as usize;
            (slice[idx].rms / note_peak_rms).clamp(0.35, 1.15)
        };
        let expr = [rms_at(0.15), rms_at(0.50), rms_at(0.85)];

        // Bow attack time (ms to reach 75% of note peak)
        let mut atk_frames = 1usize;
        for (idx, fr) in slice.iter().enumerate() {
            if fr.rms >= note_peak_rms * 0.75 {
                atk_frames = idx.max(1);
                break;
            }
        }
        let atk_ms = ((atk_frames as i32) * 10).clamp(5, 50);

        // Vibrato analysis on the middle 70% of the note
        let (vib_cents, vib_rate, vib_delay) = measure_vibrato(slice, med_midi_f, dur_s);

        // Portamento glide detection from initial pitch frames
        let porta_ms = if seg_idx > 0 {
            let prev_end_pitch = frames[segments[seg_idx - 1].1.saturating_sub(1)].midi_f;
            measure_portamento(slice, med_midi_f, prev_end_pitch)
        } else {
            0
        };

        // Articulation classification from real acoustic measurements
        let prev_midi_opt = notes.last().map(|n: &ExtractedNote| n.midi);
        let art = classify_articulation(
            dur_s,
            atk_ms,
            expr,
            vib_cents,
            vib_rate,
            midi,
            prev_midi_opt,
            slice,
        );

        let bow = if seg_idx % 2 == 0 { "down" } else { "up" };
        let rel_ms = if matches!(art, "staccato" | "pizzicato") {
            55
        } else {
            (dur_s * 120.0).round().clamp(65.0, 160.0) as i32
        };

        let ss = if matches!(art, "staccato" | "pizzicato" | "marcato" | "slide_octave_down") {
            0.0
        } else if atk_ms >= 30 {
            0.18
        } else {
            0.08
        };
        let se = if dur_s < 0.5 { 0.60 } else { 0.95 };

        notes.push(ExtractedNote {
            start_s: slice.first().unwrap().time_s,
            end_s: slice.last().unwrap().time_s + 0.01,
            midi,
            vel,
            art,
            bow,
            expr,
            vib_cents,
            vib_rate,
            vib_delay,
            porta_ms,
            atk_ms,
            rel_ms,
            rubato_ms: 0,
            ss,
            se,
        });
    }

    // Estimate micro-timing rubato (ms) from local IOI deviation vs median IOI
    if notes.len() >= 4 {
        let mut iois: Vec<f64> = notes
            .windows(2)
            .map(|w| (w[1].start_s - w[0].start_s).max(0.05))
            .collect();
        iois.sort_by(|a, b| a.total_cmp(b));
        let med_ioi = iois[iois.len() / 2];
        for i in 1..notes.len() {
            let ioi = notes[i].start_s - notes[i - 1].start_s;
            let nearest_mult = (ioi / med_ioi).round().max(1.0);
            let dev_ms = ((ioi - nearest_mult * med_ioi) * 1000.0).round() as i32;
            notes[i].rubato_ms = dev_ms.clamp(-25, 35);
        }
    }

    notes
}

fn measure_vibrato(slice: &[FrameFeature], center_midi: f32, dur_s: f64) -> (i32, f32, f32) {
    if slice.len() < 25 || dur_s < 0.28 {
        return (0, 5.2, 0.14);
    }
    let start = slice.len() / 6;
    let end = slice.len() - slice.len() / 8;
    if end <= start + 10 {
        return (0, 5.2, 0.14);
    }

    let cents: Vec<f32> = slice[start..end]
        .iter()
        .filter_map(|f| f.midi_f.map(|m| (m - center_midi) * 100.0))
        .collect();
    if cents.len() < 10 {
        return (0, 5.2, 0.14);
    }

    let mean = cents.iter().sum::<f32>() / cents.len() as f32;
    let var = cents.iter().map(|c| (c - mean).powi(2)).sum::<f32>() / cents.len() as f32;
    let depth = (var.sqrt() * std::f32::consts::SQRT_2).round() as i32; // sine peak amplitude

    // Count zero crossings around `mean` to estimate vibrato rate (Hz)
    let mut crossings = 0usize;
    for w in cents.windows(2) {
        if (w[0] - mean) * (w[1] - mean) < 0.0 {
            crossings += 1;
        }
    }
    let span_s = (cents.len() as f32) * 0.010;
    let rate = if crossings >= 2 {
        ((crossings as f32 / 2.0) / span_s.max(0.1)).clamp(4.4, 7.5)
    } else {
        5.4
    };

    // Estimate onset delay (first frame exceeding 10 cents deviation)
    let mut delay_s = 0.14f32;
    for (idx, fr) in slice.iter().enumerate() {
        if let Some(m) = fr.midi_f {
            if ((m - center_midi) * 100.0).abs() >= 10.0 {
                delay_s = ((idx as f32) * 0.010).clamp(0.08, 0.28);
                break;
            }
        }
    }

    if depth < 6 {
        (0, 5.2, 0.15)
    } else {
        (depth.clamp(6, 35), rate, delay_s)
    }
}

fn measure_portamento(slice: &[FrameFeature], center_midi: f32, prev_midi: Option<f32>) -> i32 {
    let Some(pm) = prev_midi else { return 0 };
    if (center_midi - pm).abs() < 2.5 || slice.len() < 12 {
        return 0;
    }
    let dir = (center_midi - pm).signum();
    let mut glide_frames = 0usize;
    for fr in slice.iter().take(15) {
        if let Some(m) = fr.midi_f {
            let err = (center_midi - m) * dir;
            if err > 0.35 && err < (center_midi - pm).abs() {
                glide_frames += 1;
            } else {
                break;
            }
        }
    }
    if glide_frames >= 3 {
        ((glide_frames as i32) * 10).clamp(30, 120)
    } else {
        0
    }
}

#[allow(clippy::too_many_arguments)]
fn classify_articulation(
    dur_s: f64,
    atk_ms: i32,
    expr: [f32; 3],
    vib_cents: i32,
    vib_rate: f32,
    midi: i32,
    prev_midi: Option<i32>,
    slice: &[FrameFeature],
) -> &'static str {
    // Rapid pitch oscillation > 6.6 Hz with wide excursion -> trill
    if vib_cents >= 32 && vib_rate >= 6.6 && dur_s >= 0.45 {
        return "trill_half";
    }
    // Descending octave slide
    if prev_midi.map(|p| midi - p == -12).unwrap_or(false) && dur_s >= 0.45 {
        return "slide_octave_down";
    }
    // Short notes: pizzicato vs staccato vs marcato
    if dur_s < 0.24 {
        if atk_ms <= 15 && expr[2] < expr[0] * 0.55 {
            return "pizzicato";
        }
        return "staccato";
    }
    // Strong front-loaded percussive decay -> pizzicato
    if dur_s < 0.48 && atk_ms <= 15 && expr[1] < expr[0] * 0.65 && expr[2] < expr[0] * 0.40 && vib_cents < 5 {
        return "pizzicato";
    }
    // Strong loud attack with immediate decay -> marcato
    if atk_ms <= 15 && expr[0] >= 0.92 && expr[2] < 0.72 && slice.len() < 70 {
        return "marcato";
    }
    // Sustained crescendo swell
    if dur_s >= 0.95 && expr[2] > expr[0] * 1.35 {
        return "crescendo";
    }
    // Sustained vibrato vs smooth legato
    if vib_cents >= 12 && dur_s >= 0.45 {
        "expressive_vib"
    } else if vib_cents >= 7 && dur_s >= 0.50 {
        "sustain_vib"
    } else {
        "legato"
    }
}

fn split_into_phrases(notes: &[ExtractedNote]) -> Vec<Vec<ExtractedNote>> {
    let mut phrases = Vec::new();
    let mut cur = Vec::new();

    for n in notes {
        if let Some(last) = cur.last() {
            let last: &ExtractedNote = last;
            let gap = n.start_s - last.end_s;
            if gap > 0.35 || cur.len() >= 16 {
                phrases.push(cur);
                cur = Vec::new();
            }
        }
        cur.push(n.clone());
    }
    if !cur.is_empty() {
        phrases.push(cur);
    }
    phrases
}

fn estimate_bpm(notes: &[ExtractedNote]) -> f64 {
    if notes.len() < 3 {
        return 90.0;
    }
    let mut iois: Vec<f64> = notes
        .windows(2)
        .map(|w| w[1].start_s - w[0].start_s)
        .filter(|&d| d >= 0.12 && d <= 2.0)
        .collect();
    if iois.is_empty() {
        return 90.0;
    }
    iois.sort_by(|a, b| a.total_cmp(b));
    let med = iois[iois.len() / 2];
    let mut bpm = 60.0 / med;
    while bpm < 56.0 {
        bpm *= 2.0;
    }
    while bpm > 152.0 {
        bpm *= 0.5;
    }
    bpm.clamp(56.0, 152.0)
}

fn quantize_duration(beats: f32) -> f32 {
    const GRID: &[f32] = &[0.25, 0.33, 0.50, 0.75, 1.00, 1.50, 2.00, 3.00, 4.00];
    *GRID
        .iter()
        .min_by(|a, b| (**a - beats).abs().total_cmp(&(**b - beats).abs()))
        .unwrap_or(&1.0)
}

fn fmt_interval(iv: Option<i32>) -> String {
    match iv {
        None => "none".to_string(),
        Some(0) => "0".to_string(),
        Some(v) if v > 0 => format!("+{v}"),
        Some(v) => format!("{v}"),
    }
}
