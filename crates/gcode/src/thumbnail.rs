// SPDX-License-Identifier: AGPL-3.0-or-later
//! Miniatury płyty do G-code: programowy rasterizer siatki (bufor Z, cieniowanie,
//! wygładzanie przez nadpróbkowanie) i kodowanie PNG / QOI w blokach
//! `; thumbnail begin` / `; thumbnail_QOI begin`, rozpoznawanych przez
//! Moonrakera (Mainsail, Fluidd, KlipperScreen), OctoPrint i drukarki Prusa.

use base64::Engine as _;
use mesh::TriangleMesh;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Qoi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub width: u32,
    pub height: u32,
    pub format: Format,
}

/// Parsuje ustawienie `thumbnails` w składni PrusaSlicera: `16x16/QOI, 300x300/PNG`
/// (format opcjonalny, domyślnie PNG). Zwraca rozmiary i nieobsługiwane wpisy.
pub fn parse_specs(s: &str) -> (Vec<Spec>, Vec<String>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for item in s.split([',', ';']).map(str::trim).filter(|i| !i.is_empty()) {
        let (size, fmt) = item.split_once('/').unwrap_or((item, "PNG"));
        let format = match fmt.trim().to_ascii_uppercase().as_str() {
            "PNG" => Some(Format::Png),
            "QOI" => Some(Format::Qoi),
            _ => None,
        };
        let dims = size
            .trim()
            .split_once(['x', 'X'])
            .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)));
        match (dims, format) {
            (Some((w, h)), Some(format)) if (1..=1024).contains(&w) && (1..=1024).contains(&h) => {
                out.push(Spec { width: w, height: h, format })
            }
            _ => bad.push(item.to_string()),
        }
    }
    (out, bad)
}

/// Obraz RGBA 8 bit.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Renderuje siatkę w rzucie aksonometrycznym (z przodu, z góry), dopasowaną do rozmiaru,
/// na przezroczystym tle, w kolorze `color` (sRGB).
pub fn render(mesh: &TriangleMesh, width: u32, height: u32, color: [u8; 3]) -> Image {
    let ss: u32 = if width.max(height) <= 64 { 4 } else { 3 };
    let (w, h) = ((width * ss) as usize, (height * ss) as usize);
    let (az, el) = (-30f64.to_radians(), 35f64.to_radians());
    let (sa, ca, se, ce) = (az.sin(), az.cos(), el.sin(), el.cos());
    // Rzut: u w prawo, v w górę, d = odległość od kamery.
    let project = |x: f64, y: f64, z: f64| {
        let x1 = x * ca - y * sa;
        let y1 = x * sa + y * ca;
        (x1, z * ce + y1 * se, y1 * ce - z * se)
    };
    let pts: Vec<(f64, f64, f64)> = mesh.vertices.iter().map(|v| project(v.x, v.y, v.z)).collect();
    let mut img = Image { width, height, rgba: vec![0; (width * height * 4) as usize] };
    if pts.is_empty() || mesh.triangles.is_empty() {
        return img;
    }
    let (mut umin, mut umax, mut vmin, mut vmax) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(u, v, _) in &pts {
        umin = umin.min(u);
        umax = umax.max(u);
        vmin = vmin.min(v);
        vmax = vmax.max(v);
    }
    let margin = 0.06;
    let scale = ((w as f64 * (1.0 - 2.0 * margin)) / (umax - umin).max(1e-9))
        .min((h as f64 * (1.0 - 2.0 * margin)) / (vmax - vmin).max(1e-9));
    let (cu, cv) = ((umin + umax) / 2.0, (vmin + vmax) / 2.0);
    let screen: Vec<(f64, f64, f64)> = pts
        .iter()
        .map(|&(u, v, d)| ((u - cu) * scale + w as f64 / 2.0, h as f64 / 2.0 - (v - cv) * scale, d))
        .collect();

    // Światło: z przodu-góry-lewej w układzie kamery, plus słabe światło wypełniające.
    let light = normalize([-0.45, 0.75, -0.5]);
    let base = color.map(|c| srgb_to_linear(c as f64 / 255.0));
    let mut depth = vec![f64::INFINITY; w * h];
    let mut lin = vec![[0f64; 3]; w * h];
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| screen[i as usize]);
        // Normalna w układzie kamery (u, v, d), z wierzchołków przed rzutowaniem na ekran.
        let [pa, pb, pc] = t.map(|i| pts[i as usize]);
        let n = cross(sub(pb, pa), sub(pc, pa));
        let mut n = normalize([n.0, n.1, n.2]);
        // Ściana odwrócona od kamery (d rośnie w głąb) – oświetl jej drugą stronę.
        if n[2] > 0.0 {
            n = n.map(|x| -x);
        }
        let diffuse = dot(n, light).max(0.0);
        let rim = (-n[2]).clamp(0.0, 1.0);
        let shade = 0.28 + 0.62 * diffuse + 0.18 * rim;
        let col = base.map(|c| (c * shade).min(1.0));

        let (x0, x1) =
            (a.0.min(b.0).min(c.0).floor().max(0.0) as usize, a.0.max(b.0).max(c.0).ceil().min(w as f64 - 1.0));
        let (y0, y1) =
            (a.1.min(b.1).min(c.1).floor().max(0.0) as usize, a.1.max(b.1).max(c.1).ceil().min(h as f64 - 1.0));
        if x1 < 0.0 || y1 < 0.0 {
            continue;
        }
        let area = edge(a, b, c);
        if area.abs() < 1e-12 {
            continue;
        }
        for y in y0..=y1 as usize {
            let py = y as f64 + 0.5;
            for x in x0..=x1 as usize {
                let p = (x as f64 + 0.5, py, 0.0);
                let (w0, w1, w2) = (edge(b, c, p) / area, edge(c, a, p) / area, edge(a, b, p) / area);
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let d = w0 * a.2 + w1 * b.2 + w2 * c.2;
                let i = y * w + x;
                if d < depth[i] {
                    depth[i] = d;
                    lin[i] = col;
                }
            }
        }
    }

    // Uśrednienie bloków ss×ss (w przestrzeni liniowej, z kanałem alfa).
    let n = (ss * ss) as f64;
    for y in 0..height as usize {
        for x in 0..width as usize {
            let (mut acc, mut cover) = ([0f64; 3], 0f64);
            for sy in 0..ss as usize {
                for sx in 0..ss as usize {
                    let i = (y * ss as usize + sy) * w + x * ss as usize + sx;
                    if depth[i].is_finite() {
                        cover += 1.0;
                        for k in 0..3 {
                            acc[k] += lin[i][k];
                        }
                    }
                }
            }
            let o = (y * width as usize + x) * 4;
            if cover > 0.0 {
                for k in 0..3 {
                    img.rgba[o + k] = (linear_to_srgb(acc[k] / cover) * 255.0).round() as u8;
                }
                img.rgba[o + 3] = (cover / n * 255.0).round() as u8;
            }
        }
    }
    img
}

fn sub(a: (f64, f64, f64), b: (f64, f64, f64)) -> (f64, f64, f64) {
    (a.0 - b.0, a.1 - b.1, a.2 - b.2)
}
fn cross(a: (f64, f64, f64), b: (f64, f64, f64)) -> (f64, f64, f64) {
    (a.1 * b.2 - a.2 * b.1, a.2 * b.0 - a.0 * b.2, a.0 * b.1 - a.1 * b.0)
}
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    v.map(|x| x / l)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn edge(a: (f64, f64, f64), b: (f64, f64, f64), p: (f64, f64, f64)) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}
fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn linear_to_srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

pub fn encode_png(img: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        let mut w = enc.write_header().expect("nagłówek PNG");
        w.write_image_data(&img.rgba).expect("dane PNG");
    }
    out
}

/// Koder QOI (https://qoiformat.org) – format miniatur drukarek Prusa.
pub fn encode_qoi(img: &Image) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + img.rgba.len() / 2);
    out.extend_from_slice(b"qoif");
    out.extend_from_slice(&img.width.to_be_bytes());
    out.extend_from_slice(&img.height.to_be_bytes());
    out.extend_from_slice(&[4, 0]);
    let hash = |p: [u8; 4]| (p[0] as usize * 3 + p[1] as usize * 5 + p[2] as usize * 7 + p[3] as usize * 11) % 64;
    let mut index = [[0u8; 4]; 64];
    let mut prev = [0u8, 0, 0, 255];
    let mut run = 0u8;
    let px: Vec<[u8; 4]> = img.rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    for (i, &p) in px.iter().enumerate() {
        if p == prev {
            run += 1;
            if run == 62 || i == px.len() - 1 {
                out.push(0xc0 | (run - 1));
                run = 0;
            }
            continue;
        }
        if run > 0 {
            out.push(0xc0 | (run - 1));
            run = 0;
        }
        let h = hash(p);
        if index[h] == p {
            out.push(h as u8);
        } else {
            index[h] = p;
            if p[3] == prev[3] {
                let dr = p[0].wrapping_sub(prev[0]) as i8;
                let dg = p[1].wrapping_sub(prev[1]) as i8;
                let db = p[2].wrapping_sub(prev[2]) as i8;
                let (dr_dg, db_dg) = (dr.wrapping_sub(dg), db.wrapping_sub(dg));
                if (-2..=1).contains(&dr) && (-2..=1).contains(&dg) && (-2..=1).contains(&db) {
                    out.push(0x40 | (((dr + 2) as u8) << 4) | (((dg + 2) as u8) << 2) | (db + 2) as u8);
                } else if (-32..=31).contains(&dg) && (-8..=7).contains(&dr_dg) && (-8..=7).contains(&db_dg) {
                    out.push(0x80 | (dg + 32) as u8);
                    out.push((((dr_dg + 8) as u8) << 4) | (db_dg + 8) as u8);
                } else {
                    out.extend_from_slice(&[0xfe, p[0], p[1], p[2]]);
                }
            } else {
                out.extend_from_slice(&[0xff, p[0], p[1], p[2], p[3]]);
            }
        }
        prev = p;
    }
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
    out
}

/// Blok komentarzy z miniaturą (base64 po 78 znaków w linii, jak w PrusaSlicerze).
pub fn gcode_block(spec: &Spec, data: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(data);
    let tag = match spec.format {
        Format::Png => "thumbnail",
        Format::Qoi => "thumbnail_QOI",
    };
    let mut s = String::new();
    let _ = writeln!(s, ";\n; {tag} begin {}x{} {}", spec.width, spec.height, b64.len());
    for chunk in b64.as_bytes().chunks(78) {
        let _ = writeln!(s, "; {}", std::str::from_utf8(chunk).unwrap_or_default());
    }
    let _ = writeln!(s, "; {tag} end\n;");
    s
}

/// Wszystkie miniatury z ustawienia `thumbnails` jako tekst do nagłówka G-code.
pub fn gcode_thumbnails(mesh: &TriangleMesh, specs: &[Spec], color: [u8; 3]) -> String {
    let mut s = String::new();
    for spec in specs {
        let img = render(mesh, spec.width, spec.height, color);
        let data = match spec.format {
            Format::Png => encode_png(&img),
            Format::Qoi => encode_qoi(&img),
        };
        s.push_str(&gcode_block(spec, &data));
    }
    s
}

/// `#RRGGBB` → RGB; jasne, prawie białe kolory przyciemniane, żeby model był widoczny na ekranie drukarki.
pub fn parse_color(s: &str) -> [u8; 3] {
    let h = s.trim().trim_start_matches('#');
    let rgb = (h.len() >= 6)
        .then(|| {
            let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
            Some([p(0)?, p(2)?, p(4)?])
        })
        .flatten()
        .unwrap_or([0xec, 0x8f, 0x2a]);
    let lum = 0.2126 * rgb[0] as f64 + 0.7152 * rgb[1] as f64 + 0.0722 * rgb[2] as f64;
    if lum > 225.0 { rgb.map(|c| (c as f64 * 0.82) as u8) } else { rgb }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::Vec3;

    fn cube() -> TriangleMesh {
        let v = |x, y, z| Vec3::new(x, y, z);
        let vertices = vec![
            v(0., 0., 0.),
            v(10., 0., 0.),
            v(10., 10., 0.),
            v(0., 10., 0.),
            v(0., 0., 10.),
            v(10., 0., 10.),
            v(10., 10., 10.),
            v(0., 10., 10.),
        ];
        let triangles = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        TriangleMesh { vertices, triangles }
    }

    #[test]
    fn specs_parse_like_prusaslicer() {
        let (s, bad) = parse_specs("16x16/QOI, 313x173/QOI; 300x300/PNG, 96x96, 32x32/JPG, foo");
        assert_eq!(s.len(), 4);
        assert_eq!(s[1], Spec { width: 313, height: 173, format: Format::Qoi });
        assert_eq!(s[3].format, Format::Png);
        assert_eq!(bad, vec!["32x32/JPG", "foo"]);
    }

    #[test]
    fn render_fills_center_and_leaves_corners_transparent() {
        let img = render(&cube(), 48, 48, [200, 100, 50]);
        let a = |x: usize, y: usize| img.rgba[(y * 48 + x) * 4 + 3];
        assert_eq!(a(24, 24), 255);
        assert_eq!(a(0, 0), 0);
        // Górna ściana jaśniejsza niż boczne – cieniowanie działa.
        let opaque: Vec<u8> = img.rgba.chunks(4).filter(|p| p[3] == 255).map(|p| p[0]).collect();
        assert!(opaque.iter().max().unwrap() - opaque.iter().min().unwrap() > 20);
    }

    #[test]
    fn png_and_qoi_are_valid() {
        let img = render(&cube(), 40, 30, [80, 160, 240]);
        let png = encode_png(&img);
        let dec = png::Decoder::new(std::io::Cursor::new(&png));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(buf, img.rgba);

        let qoi = encode_qoi(&img);
        assert_eq!(&qoi[..4], b"qoif");
        assert_eq!(decode_qoi(&qoi), img.rgba);
    }

    /// Minimalny dekoder QOI do testu kodera.
    fn decode_qoi(d: &[u8]) -> Vec<u8> {
        let n = u32::from_be_bytes(d[4..8].try_into().unwrap()) as usize
            * u32::from_be_bytes(d[8..12].try_into().unwrap()) as usize;
        let mut out = Vec::with_capacity(n * 4);
        let mut index = [[0u8; 4]; 64];
        let mut p = [0u8, 0, 0, 255];
        let mut i = 14;
        while out.len() < n * 4 {
            let b = d[i];
            i += 1;
            let mut run = 1;
            match b {
                0xfe => {
                    p[..3].copy_from_slice(&d[i..i + 3]);
                    i += 3;
                }
                0xff => {
                    p.copy_from_slice(&d[i..i + 4]);
                    i += 4;
                }
                _ => match b >> 6 {
                    0 => p = index[b as usize],
                    1 => {
                        p[0] = p[0].wrapping_add((b >> 4 & 3).wrapping_sub(2));
                        p[1] = p[1].wrapping_add((b >> 2 & 3).wrapping_sub(2));
                        p[2] = p[2].wrapping_add((b & 3).wrapping_sub(2));
                    }
                    2 => {
                        let dg = (b & 63).wrapping_sub(32);
                        let b2 = d[i];
                        i += 1;
                        p[0] = p[0].wrapping_add(dg.wrapping_add((b2 >> 4).wrapping_sub(8)));
                        p[1] = p[1].wrapping_add(dg);
                        p[2] = p[2].wrapping_add(dg.wrapping_add((b2 & 15).wrapping_sub(8)));
                    }
                    _ => run = (b & 63) as usize + 1,
                },
            }
            index[(p[0] as usize * 3 + p[1] as usize * 5 + p[2] as usize * 7 + p[3] as usize * 11) % 64] = p;
            for _ in 0..run {
                out.extend_from_slice(&p);
            }
        }
        out
    }

    #[test]
    fn gcode_block_matches_moonraker_format() {
        let spec = Spec { width: 2, height: 2, format: Format::Png };
        let s = gcode_block(&spec, &[1u8; 100]);
        let first = s.lines().nth(1).unwrap();
        let len: usize = first.rsplit(' ').next().unwrap().parse().unwrap();
        let body: String = s.lines().skip(2).take_while(|l| !l.contains("end")).map(|l| &l[2..]).collect();
        assert_eq!(body.len(), len);
        assert!(s.contains("; thumbnail end"));
        assert!(s.lines().all(|l| l.len() <= 80));
    }
}
