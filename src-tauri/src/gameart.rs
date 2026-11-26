//! Real Minecraft visuals, read at runtime from the game files already on this PC.
//! Nothing of Mojang's ships inside the launcher itself.

use crate::paths::Paths;
use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use zip::ZipArchive;

const PANORAMA: &str = "minecraft/textures/gui/title/background/panorama_";
const FONT_ROOTS: [&str; 2] = ["assets/minecraft/font/include/default.json", "assets/minecraft/font/default.json"];

fn jars_in(versions: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(versions)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let jar = e.path().join(format!("{name}.jar"));
            Some((std::fs::metadata(&jar).ok()?.modified().ok()?, jar))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Game files installed here, then those of the official launcher.
fn candidates(paths: &Paths) -> Vec<PathBuf> {
    let mut out = jars_in(&paths.versions());
    if let Some(appdata) = dirs::config_dir() {
        out.extend(jars_in(&appdata.join(".minecraft").join("versions")));
    }
    out
}

fn read_entry(zip: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    zip.by_name(name).ok()?.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn open(path: &Path) -> Option<ZipArchive<File>> {
    ZipArchive::new(File::open(path).ok()?).ok()
}

fn object_in_index(assets: &Path, index: &Path, key: &str) -> Option<Vec<u8>> {
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(index).ok()?).ok()?;
    let hash = json["objects"][key]["hash"].as_str()?;
    std::fs::read(assets.join("objects").join(hash.get(..2)?).join(hash)).ok()
}

fn index_files(assets: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(assets.join("indexes"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, p)| p).collect()
}

const STEVE_ENTRIES: [&str; 2] = ["assets/minecraft/textures/entity/player/wide/steve.png", "assets/minecraft/textures/entity/steve.png"];

/// The game's default character: from installed game files, or the copy fetched from Mojang.
pub fn steve(paths: &Paths) -> Option<Vec<u8>> {
    candidates(paths)
        .iter()
        .filter_map(|jar| open(jar))
        .find_map(|mut zip| STEVE_ENTRIES.iter().find_map(|entry| read_entry(&mut zip, entry)))
        .or_else(|| std::fs::read(paths.meta().join("steve.png")).ok())
}

/// One face of the title-screen panorama: the profile's own version if it's downloaded,
/// otherwise the newest one found here or in the official launcher's folder.
pub fn panorama(paths: &Paths, version: &str, face: u8) -> Option<Vec<u8>> {
    let key = format!("{PANORAMA}{}.png", face.min(5));
    let version_file = paths.versions().join(version).join(format!("{version}.json"));
    let own_index = std::fs::read(version_file)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["assetIndex"]["id"].as_str().map(str::to_string));
    if let Some(id) = own_index {
        let found = object_in_index(&paths.assets(), &paths.assets().join("indexes").join(format!("{id}.json")), &key);
        if found.is_some() {
            return found;
        }
    }
    let official = dirs::config_dir().map(|d| d.join(".minecraft").join("assets"));
    std::iter::once(paths.assets())
        .chain(official)
        .find_map(|root| index_files(&root).iter().find_map(|index| object_in_index(&root, index, &key)))
}

// ---- Font ------------------------------------------------------------------

#[derive(Deserialize)]
struct FontFile {
    providers: Vec<Provider>,
}

#[derive(Deserialize)]
struct Provider {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    ascent: i32,
    #[serde(default)]
    height: Option<i32>,
    #[serde(default)]
    chars: Vec<String>,
}

/// One filled block of a glyph, in font units: x0, y0, x1, y1.
type Rect = [i32; 4];

#[derive(Clone, Default)]
struct Glyph {
    advance: i32,
    rects: Vec<Rect>,
}

/// A game pixel is 128 font units, so a font size of 8px draws one screen pixel per game pixel.
const UNIT: i32 = 128;
const UNITS_PER_EM: u16 = 1024;

struct Sheet {
    width: usize,
    height: usize,
    alpha: Vec<u8>,
}

fn decode_sheet(bytes: &[u8]) -> Result<Sheet> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut pixels)?;
    let (width, height) = (frame.width as usize, frame.height as usize);
    let step = frame.line_size / width;
    let alpha = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| pixels[y * frame.line_size + x * step + step - 1])
        .collect();
    Ok(Sheet { width, height, alpha })
}

/// Merges rows of filled pixels into as few rectangles as possible, which also avoids seams.
fn rects_for(sheet: &Sheet, cell: (usize, usize, usize, usize), ascent: i32, scale: f32) -> (Vec<Rect>, i32) {
    let (cx, cy, cw, ch) = cell;
    let filled = |x: usize, y: usize| sheet.alpha[(cy + y) * sheet.width + cx + x] != 0;
    let mut width = 0;
    let mut open: Vec<(usize, usize, usize)> = Vec::new(); // start x, end x, first row
    let mut done: Vec<(usize, usize, usize, usize)> = Vec::new();

    for y in 0..=ch {
        let mut runs = Vec::new();
        if y < ch {
            let mut x = 0;
            while x < cw {
                if !filled(x, y) {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < cw && filled(x, y) {
                    x += 1;
                }
                width = width.max(x);
                runs.push((start, x));
            }
        }
        let mut next = Vec::new();
        for &(a, b, top) in &open {
            if runs.contains(&(a, b)) {
                next.push((a, b, top));
            } else {
                done.push((a, b, top, y));
            }
        }
        for &(a, b) in &runs {
            if !next.iter().any(|&(x, z, _)| (x, z) == (a, b)) {
                next.push((a, b, y));
            }
        }
        open = next;
    }

    let px = |v: usize| (v as f32 * scale * UNIT as f32).round() as i32;
    let rects = done
        .into_iter()
        .map(|(a, b, top, bottom)| [px(a), ascent * UNIT - px(bottom), px(b), ascent * UNIT - px(top)])
        .collect();
    (rects, width as i32)
}

fn load_providers(zip: &mut ZipArchive<File>, entry: &str, glyphs: &mut BTreeMap<u16, Glyph>, depth: u8) -> Result<()> {
    let bytes = read_entry(zip, entry).with_context(|| format!("{entry} yok"))?;
    let file: FontFile = serde_json::from_slice(&bytes)?;
    for provider in file.providers {
        match provider.kind.as_str() {
            "reference" if depth < 3 => {
                let name = provider.id.strip_prefix("minecraft:").unwrap_or(&provider.id);
                // Unifont covers every script at a much larger size; it has no place in a UI font.
                if !name.contains("unifont") {
                    let _ = load_providers(zip, &format!("assets/minecraft/font/{name}.json"), glyphs, depth + 1);
                }
            }
            "bitmap" => {
                let name = provider.file.strip_prefix("minecraft:").unwrap_or(&provider.file);
                let Some(png) = read_entry(zip, &format!("assets/minecraft/textures/{name}")) else { continue };
                let sheet = decode_sheet(&png)?;
                let rows: Vec<Vec<char>> = provider.chars.iter().map(|r| r.chars().collect()).collect();
                let columns = rows.first().map_or(0, Vec::len);
                if rows.is_empty() || columns == 0 {
                    continue;
                }
                let (cw, ch) = (sheet.width / columns, sheet.height / rows.len());
                let scale = provider.height.unwrap_or(8) as f32 / ch as f32;
                for (r, row) in rows.iter().enumerate() {
                    for (c, &letter) in row.iter().enumerate() {
                        let code = letter as u32;
                        if code == 0 || code > 0xfffe || glyphs.contains_key(&(code as u16)) {
                            continue;
                        }
                        let (rects, width) = rects_for(&sheet, (c * cw, r * ch, cw, ch), provider.ascent, scale);
                        if width > 0 {
                            let advance = ((width as f32 * scale + 1.0) * UNIT as f32).round() as i32;
                            glyphs.insert(code as u16, Glyph { advance, rects });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// ---- TrueType writer -------------------------------------------------------

fn u16be(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}
fn i16be(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}
fn u32be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut word = [0u8; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

fn glyph_record(g: &Glyph) -> Vec<u8> {
    if g.rects.is_empty() {
        return Vec::new();
    }
    let bound = |f: fn(&Rect) -> i32, pick: fn(i32, i32) -> i32| g.rects.iter().map(f).reduce(pick).unwrap() as i16;
    let mut out = Vec::new();
    i16be(&mut out, g.rects.len() as i16);
    i16be(&mut out, bound(|r| r[0], i32::min));
    i16be(&mut out, bound(|r| r[1], i32::min));
    i16be(&mut out, bound(|r| r[2], i32::max));
    i16be(&mut out, bound(|r| r[3], i32::max));
    for i in 0..g.rects.len() {
        u16be(&mut out, (i as u16 + 1) * 4 - 1);
    }
    u16be(&mut out, 0); // no instructions
    out.extend(std::iter::repeat_n(1u8, g.rects.len() * 4)); // on-curve, full-size deltas

    // Clockwise, as TrueType expects for filled shapes: up, right, down, back to start.
    let points: Vec<(i32, i32)> = g.rects.iter().flat_map(|r| [(r[0], r[1]), (r[0], r[3]), (r[2], r[3]), (r[2], r[1])]).collect();
    let mut last = 0;
    for p in &points {
        i16be(&mut out, (p.0 - last) as i16);
        last = p.0;
    }
    last = 0;
    for p in &points {
        i16be(&mut out, (p.1 - last) as i16);
        last = p.1;
    }
    if out.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn name_table() -> Vec<u8> {
    let records: [(u16, &str); 4] = [(1, "Minecraft"), (2, "Regular"), (4, "Minecraft"), (6, "Minecraft-Regular")];
    let strings: Vec<Vec<u8>> = records.iter().map(|(_, s)| s.encode_utf16().flat_map(u16::to_be_bytes).collect()).collect();
    let mut out = Vec::new();
    u16be(&mut out, 0);
    u16be(&mut out, records.len() as u16);
    u16be(&mut out, 6 + 12 * records.len() as u16);
    let mut offset = 0;
    for ((id, _), bytes) in records.iter().zip(&strings) {
        for v in [3, 1, 0x409, *id, bytes.len() as u16, offset] {
            u16be(&mut out, v);
        }
        offset += bytes.len() as u16;
    }
    strings.iter().for_each(|s| out.extend_from_slice(s));
    out
}

fn cmap_table(codes: &[u16]) -> Vec<u8> {
    // Contiguous codes share a segment; glyph ids follow code order, starting after .notdef.
    let mut segments: Vec<(u16, u16, u16)> = Vec::new();
    for (i, &code) in codes.iter().enumerate() {
        let gid = i as u16 + 1;
        match segments.last_mut() {
            Some((_, end, _)) if *end + 1 == code => *end = code,
            _ => segments.push((code, code, gid)),
        }
    }
    let count = segments.len() as u16 + 1;
    let floor_log2 = 15 - count.leading_zeros() as u16;
    let search = 2u16 << floor_log2;

    let mut sub = Vec::new();
    for v in [4, 16 + 8 * count, 0, count * 2, search, floor_log2, count * 2 - search] {
        u16be(&mut sub, v);
    }
    segments.iter().for_each(|s| u16be(&mut sub, s.1));
    u16be(&mut sub, 0xffff);
    u16be(&mut sub, 0);
    segments.iter().for_each(|s| u16be(&mut sub, s.0));
    u16be(&mut sub, 0xffff);
    segments.iter().for_each(|s| u16be(&mut sub, s.2.wrapping_sub(s.0)));
    u16be(&mut sub, 1);
    (0..count).for_each(|_| u16be(&mut sub, 0));

    let mut out = Vec::new();
    for v in [0, 1, 3, 1] {
        u16be(&mut out, v);
    }
    u32be(&mut out, 12);
    out.extend(sub);
    out
}

fn build_ttf(glyphs: &BTreeMap<u16, Glyph>) -> Vec<u8> {
    const ASCENT: i16 = 7 * UNIT as i16 + UNIT as i16;
    const DESCENT: i16 = -2 * UNIT as i16;

    let codes: Vec<u16> = glyphs.keys().copied().collect();
    let notdef = Glyph { advance: 5 * UNIT, rects: Vec::new() };
    let all: Vec<&Glyph> = std::iter::once(&notdef).chain(glyphs.values()).collect();

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    for g in &all {
        u32be(&mut loca, glyf.len() as u32);
        glyf.extend(glyph_record(g));
    }
    u32be(&mut loca, glyf.len() as u32);

    let rects = || all.iter().flat_map(|g| g.rects.iter());
    let (x_min, x_max) = (rects().map(|r| r[0]).min().unwrap_or(0) as i16, rects().map(|r| r[2]).max().unwrap_or(0) as i16);
    let (y_min, y_max) = (rects().map(|r| r[1]).min().unwrap_or(0) as i16, rects().map(|r| r[3]).max().unwrap_or(0) as i16);
    let max_advance = all.iter().map(|g| g.advance).max().unwrap_or(0) as u16;
    let max_contours = all.iter().map(|g| g.rects.len()).max().unwrap_or(0) as u16;

    let mut head = Vec::new();
    u32be(&mut head, 0x0001_0000);
    u32be(&mut head, 0x0001_0000);
    u32be(&mut head, 0); // checkSumAdjustment, filled in last
    u32be(&mut head, 0x5f0f_3cf5);
    u16be(&mut head, 0x000b);
    u16be(&mut head, UNITS_PER_EM);
    head.extend_from_slice(&[0; 16]); // created, modified
    for v in [x_min, y_min, x_max, y_max] {
        i16be(&mut head, v);
    }
    for v in [0u16, 8] {
        u16be(&mut head, v);
    }
    for v in [2i16, 1, 0] {
        i16be(&mut head, v);
    }

    let mut hhea = Vec::new();
    u32be(&mut hhea, 0x0001_0000);
    for v in [ASCENT, DESCENT, 0] {
        i16be(&mut hhea, v);
    }
    u16be(&mut hhea, max_advance);
    for v in [x_min, 0, x_max, 1, 0, 0, 0, 0, 0, 0, 0] {
        i16be(&mut hhea, v);
    }
    u16be(&mut hhea, all.len() as u16);

    let mut maxp = Vec::new();
    u32be(&mut maxp, 0x0001_0000);
    for v in [all.len() as u16, max_contours * 4, max_contours, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
        u16be(&mut maxp, v);
    }

    let mut hmtx = Vec::new();
    for g in &all {
        u16be(&mut hmtx, g.advance as u16);
        i16be(&mut hmtx, g.rects.iter().map(|r| r[0]).min().unwrap_or(0) as i16);
    }

    let mut os2 = Vec::new();
    u16be(&mut os2, 3);
    i16be(&mut os2, 6 * UNIT as i16);
    for v in [400u16, 5, 0] {
        u16be(&mut os2, v);
    }
    os2.extend_from_slice(&[0; 20]); // sub/superscript and strikeout metrics
    i16be(&mut os2, 0);
    os2.extend_from_slice(&[0; 10]); // panose
    os2.extend_from_slice(&[0; 16]); // unicode ranges
    os2.extend_from_slice(b"KYKS");
    u16be(&mut os2, 0x0040);
    u16be(&mut os2, codes.first().copied().unwrap_or(32));
    u16be(&mut os2, codes.last().copied().unwrap_or(32));
    for v in [ASCENT, DESCENT, 0] {
        i16be(&mut os2, v);
    }
    u16be(&mut os2, ASCENT as u16);
    u16be(&mut os2, (-DESCENT) as u16);
    u32be(&mut os2, 1);
    u32be(&mut os2, 0);
    for v in [5 * UNIT as i16, 7 * UNIT as i16, 0, 32, 1] {
        i16be(&mut os2, v);
    }

    let mut post = Vec::new();
    u32be(&mut post, 0x0003_0000);
    post.extend_from_slice(&[0; 28]);

    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2),
        (b"cmap", cmap_table(&codes)),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name_table()),
        (b"post", post),
    ];

    let count = tables.len() as u16;
    let floor_log2 = 15 - count.leading_zeros() as u16;
    let search = (1u16 << floor_log2) * 16;
    let mut out = Vec::new();
    u32be(&mut out, 0x0001_0000);
    for v in [count, search, floor_log2, count * 16 - search] {
        u16be(&mut out, v);
    }

    let mut offset = 12 + 16 * tables.len() as u32;
    let mut head_at = 0;
    for (tag, data) in &tables {
        if *tag == b"head" {
            head_at = offset as usize;
        }
        out.extend_from_slice(*tag);
        u32be(&mut out, checksum(data));
        u32be(&mut out, offset);
        u32be(&mut out, data.len() as u32);
        offset += (data.len() as u32 + 3) & !3;
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize((out.len() + 3) & !3, 0);
    }
    let adjust = 0xb1b0_afbau32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
    out
}

fn font_from_jar(jar: &Path) -> Result<Vec<u8>> {
    let mut zip = open(jar).ok_or_else(|| anyhow!("oyun dosyası açılamadı"))?;
    let root = FONT_ROOTS.iter().find(|r| zip.by_name(r).is_ok()).ok_or_else(|| anyhow!("font tanımı yok"))?;
    let mut glyphs = BTreeMap::new();
    load_providers(&mut zip, root, &mut glyphs, 0)?;
    glyphs.insert(32, Glyph { advance: 4 * UNIT, rects: Vec::new() });
    Ok(build_ttf(&glyphs))
}

/// The game's font as a TrueType file, built once from an installed game and then kept.
pub fn font(paths: &Paths) -> Option<Vec<u8>> {
    let cache = paths.meta().join("mcfont.ttf");
    if let Ok(bytes) = std::fs::read(&cache) {
        return Some(bytes);
    }
    let bytes = candidates(paths).iter().find_map(|jar| font_from_jar(jar).ok())?;
    let _ = std::fs::create_dir_all(paths.meta());
    let _ = std::fs::write(&cache, &bytes);
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(rows: &[&str]) -> Sheet {
        let width = rows[0].len();
        let alpha = rows.iter().flat_map(|r| r.bytes().map(|b| if b == b'#' { 255 } else { 0 })).collect();
        Sheet { width, height: rows.len(), alpha }
    }

    #[test]
    fn identical_rows_merge_into_one_rectangle() {
        let s = sheet(&["##..", "##..", "...."]);
        let (rects, width) = rects_for(&s, (0, 0, 4, 3), 7, 1.0);
        assert_eq!(width, 2);
        assert_eq!(rects, vec![[0, 5 * UNIT, 2 * UNIT, 7 * UNIT]]);
    }

    #[test]
    fn glyph_record_has_four_points_per_block() {
        let g = Glyph { advance: 256, rects: vec![[0, 0, 128, 128], [256, 0, 384, 128]] };
        let rec = glyph_record(&g);
        assert_eq!(i16::from_be_bytes([rec[0], rec[1]]), 2);
        assert_eq!(u16::from_be_bytes([rec[10], rec[11]]), 3);
        assert_eq!(u16::from_be_bytes([rec[12], rec[13]]), 7);
        assert_eq!(rec.len() % 2, 0);
    }

    #[test]
    fn font_file_has_a_valid_directory_and_checksum() {
        let glyphs = BTreeMap::from([(65u16, Glyph { advance: 768, rects: vec![[0, 0, 640, 896]] }), (67, Glyph { advance: 768, rects: vec![[0, 0, 640, 896]] })]);
        let ttf = build_ttf(&glyphs);
        assert_eq!(&ttf[..4], &[0, 1, 0, 0]);
        assert_eq!(u16::from_be_bytes([ttf[4], ttf[5]]), 10);
        assert_eq!(checksum(&ttf), 0xb1b0_afba);
    }
}
