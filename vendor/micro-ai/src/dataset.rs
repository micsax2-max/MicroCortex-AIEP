use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use crate::rng::Rng;

/// Load `prompt\tresponse` pairs from a TSV file.
pub fn load_tsv<P: AsRef<Path>>(path: P) -> io::Result<Vec<(String, String)>> {
    let f = File::open(path)?;
    let reader = BufReader::new(f);
    let mut pairs = Vec::new();
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((p, r)) = trimmed.split_once('\t') {
            pairs.push((p.trim().to_string(), r.trim().to_string()));
        }
    }
    Ok(pairs)
}

/// Write `prompt\tresponse` pairs to a TSV file.
pub fn save_tsv<P: AsRef<Path>>(path: P, pairs: &[(String, String)]) -> io::Result<()> {
    let f = File::create(path)?;
    let mut w = BufWriter::new(f);
    for (p, r) in pairs {
        writeln!(w, "{}\t{}", p.replace('\t', " "), r.replace('\t', " "))?;
    }
    w.flush()
}

fn pick<'a, T>(rng: &mut Rng, slice: &'a [T]) -> &'a T {
    &slice[rng.gen_range(slice.len())]
}

/// V2 synthetic natural-language -> PhotoCraft AI (`pcai`) AIEP DrawOp JSON generator.
/// Covers:
/// - Natural & messy phrasing, synonyms, casual shorthand, optional polite prefixes
/// - Qualitative -> numeric mapping (named positions, sizes, strengths, mood palettes)
/// - Full `pcai` DrawOp spectrum: fill, linear/radial/multi-stop mood gradients, circles,
///   rects & rounded rects, lines, stars, procedural brushes, text, 14+ filters,
///   full tone/color adjustments, layer styles, transforms, and canvas actions.
pub fn generate_pcai_dataset(count: usize, seed: u64) -> Vec<(String, String)> {
    let mut rng = Rng::new(seed);

    let colors: &[(&str, &str)] = &[
        ("red", "#e53935"),
        ("crimson", "#e53935"),
        ("blue", "#1e88e5"),
        ("sky blue", "#38bdf8"),
        ("green", "#43a047"),
        ("emerald", "#10b981"),
        ("gold", "#ffd54f"),
        ("yellow", "#facc15"),
        ("white", "#ffffff"),
        ("black", "#000000"),
        ("orange", "#fb8c00"),
        ("purple", "#8e24aa"),
        ("violet", "#7c3aed"),
        ("cyan", "#00acc1"),
        ("pink", "#ec407a"),
        ("magenta", "#d946ef"),
        ("navy", "#0b1020"),
        ("teal", "#00897b"),
        ("gray", "#64748b"),
    ];

    let named_pos: &[(&str, f32, f32)] = &[
        ("top left", 0.2, 0.2),
        ("top center", 0.5, 0.2),
        ("top right", 0.8, 0.2),
        ("center", 0.5, 0.5),
        ("middle", 0.5, 0.5),
        ("bottom left", 0.2, 0.8),
        ("bottom center", 0.5, 0.8),
        ("bottom right", 0.8, 0.8),
    ];

    let named_size: &[(&str, f32)] = &[
        ("tiny", 0.06),
        ("small", 0.12),
        ("medium", 0.2),
        ("large", 0.32),
        ("big", 0.32),
        ("huge", 0.45),
    ];

    let mood_gradients: &[(&str, &str)] = &[
        (
            "sunset",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":0,"y1":1,"stops":[{"at":0.0,"color":"#0b1026"},{"at":0.55,"color":"#6d28d9"},{"at":1.0,"color":"#f97316"}]}"##,
        ),
        (
            "aurora",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":0,"y1":1,"stops":[{"at":0.0,"color":"#040b1a"},{"at":0.5,"color":"#065f46"},{"at":1.0,"color":"#38bdf8"}]}"##,
        ),
        (
            "ocean",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":0,"y1":1,"stops":[{"at":0.0,"color":"#0c4a6e"},{"at":0.6,"color":"#0284c7"},{"at":1.0,"color":"#7dd3fc"}]}"##,
        ),
        (
            "neon",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":1,"y1":1,"stops":[{"at":0.0,"color":"#0f172a"},{"at":0.5,"color":"#ec4899"},{"at":1.0,"color":"#06b6d4"}]}"##,
        ),
        (
            "fire",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":1,"x1":0,"y1":0,"stops":[{"at":0.0,"color":"#7f1d1d"},{"at":0.5,"color":"#ea580c"},{"at":1.0,"color":"#fde047"}]}"##,
        ),
        (
            "forest",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":0,"y1":1,"stops":[{"at":0.0,"color":"#052e16"},{"at":0.6,"color":"#15803d"},{"at":1.0,"color":"#86efac"}]}"##,
        ),
        (
            "midnight",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":0,"y1":1,"stops":[{"at":0.0,"color":"#020617"},{"at":0.6,"color":"#1e1b4b"},{"at":1.0,"color":"#312e81"}]}"##,
        ),
        (
            "pastel",
            r##"{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":1,"y1":1,"stops":[{"at":0.0,"color":"#fbcfe8"},{"at":0.5,"color":"#ddd6fe"},{"at":1.0,"color":"#bae6fd"}]}"##,
        ),
    ];

    let radii = [2, 4, 6, 8, 10, 12, 16, 20];
    let amounts = [-40, -25, -15, -10, 10, 15, 20, 30, 45, 60];
    let angles = [15, 30, 45, 90, 180, -30, -45];
    let positions = [0.1, 0.2, 0.3, 0.5, 0.7, 0.8];
    let sizes = [0.05, 0.1, 0.15, 0.2, 0.3, 0.4];
    let labels = ["Hello", "PhotoCraft", "AIEP", "Studio", "Title", "Sale", "Demo", "Poster"];
    let fonts = ["sans", "serif", "mono", "bold"];
    let brush_tips = ["round", "chalk", "charcoal", "bristle", "spatter", "leaf", "grass"];

    let prefixes: &[&str] = &["", "", "", "", "please ", "can you ", "apply ", "make "];

    let mut pairs = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = rng.gen_range(18);
        let prefix = *pick(&mut rng, prefixes);
        let (mut p, r) = match kind {
            // 0: Solid Fill
            0 => {
                let &(cname, hex) = pick(&mut rng, colors);
                let p = match rng.gen_range(5) {
                    0 => format!("fill with {}", cname),
                    1 => format!("solid {} background", cname),
                    2 => format!("paint canvas {}", cname),
                    3 => format!("set background color to {}", cname),
                    _ => format!("{} bg", cname),
                };
                (p, format!(r#"{{"op":"fill","color":"{}"}}"#, hex))
            }
            // 1: Linear & Radial 2-stop gradients
            1 => {
                let &(c1, h1) = pick(&mut rng, colors);
                let &(c2, h2) = pick(&mut rng, colors);
                match rng.gen_range(3) {
                    0 => (
                        format!("horizontal gradient from {} to {}", c1, c2),
                        format!(
                            r#"{{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":1,"y1":0,"from":"{}","to":"{}"}}"#,
                            h1, h2
                        ),
                    ),
                    1 => (
                        format!("vertical gradient from {} to {}", c1, c2),
                        format!(
                            r#"{{"op":"gradient","kind":"linear","x0":0,"y0":0,"x1":0,"y1":1,"from":"{}","to":"{}"}}"#,
                            h1, h2
                        ),
                    ),
                    _ => (
                        format!("radial gradient {} to {}", c1, c2),
                        format!(
                            r#"{{"op":"gradient","kind":"radial","x0":0.5,"y0":0.5,"x1":1,"y1":0.5,"from":"{}","to":"{}"}}"#,
                            h1, h2
                        ),
                    ),
                }
            }
            // 2: Named Mood / Multi-stop Gradients
            2 => {
                let &(mood, json) = pick(&mut rng, mood_gradients);
                let p = match rng.gen_range(4) {
                    0 => format!("{} gradient background", mood),
                    1 => format!("{} sky backdrop", mood),
                    2 => format!("add {} mood gradient", mood),
                    _ => format!("{} palette gradient", mood),
                };
                (p, json.to_string())
            }
            // 3: Circle / Ellipse (explicit coords OR qualitative position + size)
            3 => {
                let &(cname, hex) = pick(&mut rng, colors);
                if rng.gen_range(2) == 0 {
                    let &cx = pick(&mut rng, &positions);
                    let &cy = pick(&mut rng, &positions);
                    let &rad = pick(&mut rng, &sizes);
                    let p = match rng.gen_range(2) {
                        0 => format!("draw {} circle at {},{} radius {}", cname, cx, cy, rad),
                        _ => format!("{} dot at {},{} r {}", cname, cx, cy, rad),
                    };
                    (
                        p,
                        format!(
                            r#"{{"op":"ellipse","cx":{},"cy":{},"r":{},"fill":"{}"}}"#,
                            cx, cy, rad, hex
                        ),
                    )
                } else {
                    let &(pos_name, cx, cy) = pick(&mut rng, named_pos);
                    let &(sz_name, rad) = pick(&mut rng, named_size);
                    let p = match rng.gen_range(2) {
                        0 => format!("put a {} {} circle in the {}", sz_name, cname, pos_name),
                        _ => format!("{} {} orb at {}", sz_name, cname, pos_name),
                    };
                    (
                        p,
                        format!(
                            r#"{{"op":"ellipse","cx":{},"cy":{},"r":{},"fill":"{}"}}"#,
                            cx, cy, rad, hex
                        ),
                    )
                }
            }
            // 4: Rectangle & Rounded Rectangle
            4 => {
                let &(cname, hex) = pick(&mut rng, colors);
                let x = positions[rng.gen_range(4)];
                let y = positions[rng.gen_range(4)];
                let w = sizes[2 + rng.gen_range(4)];
                let h = sizes[2 + rng.gen_range(4)];
                if rng.gen_range(2) == 0 {
                    let p = format!("draw {} rect at {},{} size {}x{}", cname, x, y, w, h);
                    (
                        p,
                        format!(
                            r#"{{"op":"rect","x":{},"y":{},"w":{},"h":{},"fill":"{}"}}"#,
                            x, y, w, h, hex
                        ),
                    )
                } else {
                    let p = format!("rounded {} card at {},{} size {}x{}", cname, x, y, w, h);
                    (
                        p,
                        format!(
                            r#"{{"op":"rect","x":{},"y":{},"w":{},"h":{},"radius":0.05,"fill":"{}"}}"#,
                            x, y, w, h, hex
                        ),
                    )
                }
            }
            // 5: Line
            5 => {
                let &(cname, hex) = pick(&mut rng, colors);
                let w = [0.005, 0.01, 0.02][rng.gen_range(3)];
                match rng.gen_range(3) {
                    0 => (
                        format!("draw {} horizontal divider width {}", cname, w),
                        format!(
                            r#"{{"op":"line","x0":0.1,"y0":0.5,"x1":0.9,"y1":0.5,"color":"{}","width":{}}}"#,
                            hex, w
                        ),
                    ),
                    1 => (
                        format!("draw {} vertical line width {}", cname, w),
                        format!(
                            r#"{{"op":"line","x0":0.5,"y0":0.1,"x1":0.5,"y1":0.9,"color":"{}","width":{}}}"#,
                            hex, w
                        ),
                    ),
                    _ => (
                        format!("draw {} diagonal line width {}", cname, w),
                        format!(
                            r#"{{"op":"line","x0":0.1,"y0":0.9,"x1":0.9,"y1":0.1,"color":"{}","width":{}}}"#,
                            hex, w
                        ),
                    ),
                }
            }
            // 6: Star
            6 => {
                let &(cname, hex) = pick(&mut rng, colors);
                let pts = [5, 6, 8][rng.gen_range(3)];
                let rad = sizes[1 + rng.gen_range(4)];
                let inner = ((rad * 0.45f32) * 100.0).round() / 100.0;
                let &(pos_name, cx, cy) = if rng.gen_range(2) == 0 {
                    &("center", 0.5, 0.5)
                } else {
                    pick(&mut rng, named_pos)
                };
                let p = if pos_name == "center" && rng.gen_range(2) == 0 {
                    format!("add {} {}-point star radius {}", cname, pts, rad)
                } else {
                    format!("{} {}-point star at {} radius {}", cname, pts, pos_name, rad)
                };
                (
                    p,
                    format!(
                        r#"{{"op":"star","cx":{},"cy":{},"outer_r":{},"inner_r":{},"points":{},"fill":"{}"}}"#,
                        cx, cy, rad, inner, pts, hex
                    ),
                )
            }
            // 7: Procedural Brush Stroke
            7 => {
                let &(cname, hex) = pick(&mut rng, colors);
                let &tip = pick(&mut rng, &brush_tips);
                let sz = [0.02, 0.04, 0.06][rng.gen_range(3)];
                let p = match rng.gen_range(2) {
                    0 => format!("paint {} {} brush stroke size {}", cname, tip, sz),
                    _ => format!("{} {} brush across canvas size {}", cname, tip, sz),
                };
                (
                    p,
                    format!(
                        r#"{{"op":"brush","points":[[0.15,0.5,0.6],[0.5,0.4,1.0],[0.85,0.5,0.5]],"color":"{}","size":{},"tip":"{}"}}"#,
                        hex, sz, tip
                    ),
                )
            }
            // 8: Blur Filters (numeric + qualitative + typos/shorthand)
            8 => {
                if rng.gen_range(3) == 0 {
                    let &(qual, rad) = pick(
                        &mut rng,
                        &[
                            ("subtle", 3),
                            ("light", 4),
                            ("soft", 6),
                            ("medium", 8),
                            ("strong", 14),
                            ("heavy", 20),
                        ],
                    );
                    let p = match rng.gen_range(3) {
                        0 => format!("{} blur", qual),
                        1 => format!("soften image {}", qual),
                        _ => format!("add {} gaussian blur", qual),
                    };
                    (p, format!(r#"{{"op":"filter","kind":"gaussian","radius":{}}}"#, rad))
                } else {
                    let &rad = pick(&mut rng, &radii);
                    match rng.gen_range(4) {
                        0 => (
                            format!("add gaussian blur radius {}", rad),
                            format!(r#"{{"op":"filter","kind":"gaussian","radius":{}}}"#, rad),
                        ),
                        1 => (
                            format!("gausian blur {}", rad),
                            format!(r#"{{"op":"filter","kind":"gaussian","radius":{}}}"#, rad),
                        ),
                        2 => (
                            format!("box blur radius {}", rad),
                            format!(r#"{{"op":"filter","kind":"box","radius":{}}}"#, rad),
                        ),
                        _ => {
                            let &ang = pick(&mut rng, &angles);
                            (
                                format!("motion blur radius {} angle {}", rad, ang),
                                format!(
                                    r#"{{"op":"filter","kind":"motion","radius":{},"angle":{}}}"#,
                                    rad, ang
                                ),
                            )
                        }
                    }
                }
            }
            // 9: Stylized & Enhancement Filters (vignette, sharpen, emboss, mosaic, noise, twirl, ripple, clouds, solarize, find_edges)
            9 => match rng.gen_range(9) {
                0 => {
                    let s = [0.3, 0.5, 0.7, 0.9][rng.gen_range(4)];
                    let p = match rng.gen_range(2) {
                        0 => format!("add vignette strength {}", s),
                        _ => format!("dark vignette {}", s),
                    };
                    (p, format!(r#"{{"op":"filter","kind":"vignette","strength":{}}}"#, s))
                }
                1 => (
                    if rng.gen_range(2) == 0 {
                        "sharpen image".into()
                    } else {
                        "make image crisper".into()
                    },
                    r#"{"op":"filter","kind":"sharpen"}"#.into(),
                ),
                2 => (
                    "apply emboss filter".into(),
                    r#"{"op":"filter","kind":"emboss"}"#.into(),
                ),
                3 => {
                    let rad = radii[rng.gen_range(5)];
                    (
                        format!("pixelate mosaic size {}", rad),
                        format!(r#"{{"op":"filter","kind":"mosaic","radius":{}}}"#, rad),
                    )
                }
                4 => {
                    let amt = [10, 20, 35, 50][rng.gen_range(4)];
                    (
                        format!("add film grain noise {}", amt),
                        format!(r#"{{"op":"filter","kind":"add_noise","amount":{}}}"#, amt),
                    )
                }
                5 => {
                    let &ang = pick(&mut rng, &angles);
                    (
                        format!("twirl swirl effect {}", ang),
                        format!(r#"{{"op":"filter","kind":"twirl","angle":{}}}"#, ang),
                    )
                }
                6 => (
                    "find edges outline filter".into(),
                    r#"{"op":"filter","kind":"find_edges"}"#.into(),
                ),
                7 => (
                    "solarize retro effect".into(),
                    r#"{"op":"filter","kind":"solarize"}"#.into(),
                ),
                _ => {
                    let &(c1, h1) = pick(&mut rng, colors);
                    let &(c2, h2) = pick(&mut rng, colors);
                    (
                        format!("procedural {} and {} clouds", c1, c2),
                        format!(r#"{{"op":"filter","kind":"clouds","fg":"{}","bg":"{}"}}"#, h1, h2),
                    )
                }
            },
            // 10: Tone & Color Adjustments (numeric + qualitative)
            10 => {
                if rng.gen_range(3) == 0 {
                    let &(phrase, json) = pick(
                        &mut rng,
                        &[
                            ("make it brighter", r#"{"op":"adjust","brightness":25}"#),
                            ("make it darker", r#"{"op":"adjust","brightness":-25}"#),
                            ("boost contrast", r#"{"op":"adjust","contrast":30}"#),
                            ("lower contrast", r#"{"op":"adjust","contrast":-20}"#),
                            ("make colors pop", r#"{"op":"adjust","vibrance":35}"#),
                            ("make it warmer", r##"{"op":"adjust","photo_filter_color":"#fb8c00","photo_filter_density":0.35}"##),
                            ("make it cooler", r##"{"op":"adjust","photo_filter_color":"#38bdf8","photo_filter_density":0.35}"##),
                            ("lift shadows", r#"{"op":"adjust","shadows":30}"#),
                            ("recover highlights", r#"{"op":"adjust","highlights":-30}"#),
                        ],
                    );
                    (phrase.to_string(), json.to_string())
                } else {
                    let &amt = pick(&mut rng, &amounts);
                    let field = ["brightness", "contrast", "saturation", "vibrance", "exposure", "hue"]
                        [rng.gen_range(6)];
                    let p = match rng.gen_range(3) {
                        0 => format!("set {} to {}", field, amt),
                        1 => format!("adjust {} {}", field, amt),
                        _ => format!("{} {}", field, amt),
                    };
                    (p, format!(r#"{{"op":"adjust","{}":{}}}"#, field, amt))
                }
            }
            // 11: Quick Adjustments (with shorthand)
            11 => {
                let &(phrase, quick) = pick(
                    &mut rng,
                    &[
                        ("invert colors", "invert"),
                        ("negative colors", "invert"),
                        ("desaturate to grayscale", "desaturate"),
                        ("black and white", "desaturate"),
                        ("desat", "desaturate"),
                        ("auto tone", "auto_tone"),
                        ("auto contrast", "auto_contrast"),
                        ("auto color", "auto_color"),
                        ("equalize histogram", "equalize"),
                    ],
                );
                (
                    phrase.to_string(),
                    format!(r#"{{"op":"adjust","quick":"{}"}}"#, quick),
                )
            }
            // 12: Text (with optional named position)
            12 => {
                let &text = pick(&mut rng, &labels);
                let &(cname, hex) = pick(&mut rng, colors);
                let &font = pick(&mut rng, &fonts);
                if rng.gen_range(2) == 0 {
                    let p = format!("add {} {} text {}", cname, font, text);
                    (
                        p,
                        format!(
                            r#"{{"op":"text","text":"{}","x":0.5,"y":0.5,"size":0.08,"color":"{}","font":"{}","align":"center"}}"#,
                            text, hex, font
                        ),
                    )
                } else {
                    let &(pos_name, x, y) = pick(&mut rng, named_pos);
                    let p = format!("put {} {} text {} at {}", cname, font, text, pos_name);
                    (
                        p,
                        format!(
                            r#"{{"op":"text","text":"{}","x":{},"y":{},"size":0.08,"color":"{}","font":"{}","align":"center"}}"#,
                            text, x, y, hex, font
                        ),
                    )
                }
            }
            // 13: Layer Transforms (rotate, scale, flip)
            13 => match rng.gen_range(4) {
                0 => {
                    let &deg = pick(&mut rng, &angles);
                    let p = match rng.gen_range(3) {
                        0 => format!("rotate layer {} degrees", deg),
                        1 => format!("spin {} deg", deg),
                        _ => format!("rot {}", deg),
                    };
                    (p, format!(r#"{{"op":"transform","angle_deg":{}}}"#, deg))
                }
                1 => {
                    let sc = [0.5, 0.75, 1.25, 1.5, 2.0][rng.gen_range(5)];
                    (
                        format!("scale layer to {}x", sc),
                        format!(r#"{{"op":"transform","scale_x":{},"scale_y":{}}}"#, sc, sc),
                    )
                }
                2 => (
                    if rng.gen_range(2) == 0 {
                        "flip horizontal".into()
                    } else {
                        "mirror horizontally".into()
                    },
                    r#"{"op":"transform","flip_h":true}"#.into(),
                ),
                _ => (
                    if rng.gen_range(2) == 0 {
                        "flip vertical".into()
                    } else {
                        "flip upside down".into()
                    },
                    r#"{"op":"transform","flip_v":true}"#.into(),
                ),
            },
            // 14: Layer Styles (drop_shadow, outer_glow, inner_shadow, stroke, color_overlay)
            14 => {
                let &(cname, hex) = pick(&mut rng, colors);
                let sz = [0.02, 0.04, 0.06, 0.08, 0.1][rng.gen_range(5)];
                match rng.gen_range(4) {
                    0 => (
                        format!("add {} drop shadow size {}", cname, sz),
                        format!(
                            r#"{{"op":"style","drop_shadow":{{"color":"{}","opacity":0.8,"angle":135,"distance":0.02,"size":{}}}}}"#,
                            hex, sz
                        ),
                    ),
                    1 => (
                        format!("add {} outer glow size {}", cname, sz),
                        format!(
                            r#"{{"op":"style","outer_glow":{{"color":"{}","opacity":0.85,"size":{}}}}}"#,
                            hex, sz
                        ),
                    ),
                    2 => (
                        format!("add {} stroke outline size {}", cname, sz),
                        format!(
                            r#"{{"op":"style","stroke":{{"color":"{}","opacity":1.0,"size":{}}}}}"#,
                            hex, sz
                        ),
                    ),
                    _ => (
                        format!("tint layer with {} color overlay", cname),
                        format!(
                            r#"{{"op":"style","color_overlay":{{"color":"{}","opacity":0.5}}}}"#,
                            hex
                        ),
                    ),
                }
            }
            // 15: Canvas Operations
            15 => {
                let &(phrase, action) = pick(
                    &mut rng,
                    &[
                        ("flatten all layers", "flatten"),
                        ("merge layers", "flatten"),
                        ("trim transparent edges", "trim"),
                        ("rotate canvas clockwise", "rotate_cw"),
                        ("rotate canvas counter clockwise", "rotate_ccw"),
                        ("rotate canvas 180", "rotate_180"),
                        ("flip canvas horizontal", "flip_h"),
                        ("flip canvas vertical", "flip_v"),
                    ],
                );
                (
                    phrase.to_string(),
                    format!(r#"{{"op":"canvas","action":"{}"}}"#, action),
                )
            }
            // 16: Extra natural circle / sun / moon creative prompts
            16 => {
                let &(pos_name, cx, cy) = pick(&mut rng, named_pos);
                let &(sz_name, rad) = pick(&mut rng, named_size);
                if rng.gen_range(2) == 0 {
                    (
                        format!("add a {} glowing sun at {}", sz_name, pos_name),
                        format!(
                            r##"{{"op":"ellipse","cx":{},"cy":{},"r":{},"fill":"#fde047"}}"##,
                            cx, cy, rad
                        ),
                    )
                } else {
                    (
                        format!("draw a {} moon in the {}", sz_name, pos_name),
                        format!(
                            r##"{{"op":"ellipse","cx":{},"cy":{},"r":{},"fill":"#f8fafc"}}"##,
                            cx, cy, rad
                        ),
                    )
                }
            }
            // 17: Unsharp mask / cinematic vignette presets
            _ => match rng.gen_range(2) {
                0 => {
                    let rad = [2, 4, 6][rng.gen_range(3)];
                    (
                        format!("unsharp mask radius {}", rad),
                        format!(
                            r#"{{"op":"filter","kind":"unsharp_mask","radius":{},"amount":1.5}}"#,
                            rad
                        ),
                    )
                }
                _ => (
                    "cinematic vignette".into(),
                    r#"{"op":"filter","kind":"vignette","strength":0.6,"feather":0.65}"#.into(),
                ),
            },
        };

        // Don't double-prepend polite prefixes onto sentences that already start with them.
        if !prefix.is_empty() && !p.starts_with(prefix) && !p.starts_with("make ") && !p.starts_with("apply ") {
            p = format!("{}{}", prefix, p);
        }

        pairs.push((p, r));
    }
    pairs
}
