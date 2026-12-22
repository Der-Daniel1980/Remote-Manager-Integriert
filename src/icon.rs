//! Programmsymbol: Bildschirm mit leuchtendem Prompt „>_“ und orangen Funkwellen auf schiefergrauem Verlauf (die anderen
//! Fassungen haben dasselbe Bild in Blau-Violett und Petrol – so lassen sich alle drei auseinanderhalten).
//! Aus Abstandsfunktionen gezeichnet (kantenglatt in jeder Größe) und nur mit + − × ÷ und Wurzel gerechnet, damit Windows und
//! Linux bitgleich dasselbe Bild erzeugen. Genutzt für das Fenster (widgets::app_icon), die EXE (build.rs) und
//! packaging/remote-manager-integriert.png (tests/icon.rs).
#![allow(dead_code)] // nicht jede Einbindung braucht alle Funktionen

/// Größen in der Windows-EXE
pub const ICO_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

type Rgb = [f32; 3];

const WHITE: Rgb = [1.0, 1.0, 1.0];

fn hex(c: u32) -> Rgb {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Abstand zu einem abgerundeten Rechteck (negativ = innen)
fn rrect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let qx = (x - (x0 + x1) / 2.0).abs() - ((x1 - x0) / 2.0 - r);
    let qy = (y - (y0 + y1) / 2.0).abs() - ((y1 - y0) / 2.0 - r);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn dist(x: f32, y: f32, cx: f32, cy: f32) -> f32 {
    ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt()
}

/// Abstand zur Strecke a–b (ohne Strichbreite)
fn seg(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (px, py, dx, dy) = (x - ax, y - ay, bx - ax, by - ay);
    let t = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let (ex, ey) = (px - dx * t, py - dy * t);
    (ex * ex + ey * ey).sqrt()
}

/// Abstand zum Kreisbogen um (cx, cy) von Richtung a gegen den Uhrzeigersinn bis b (Einheitsvektoren, y nach unten, < 180°)
fn arc(x: f32, y: f32, cx: f32, cy: f32, radius: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (px, py) = (x - cx, y - cy);
    if a.0 * py - a.1 * px <= 0.0 && px * b.1 - py * b.0 <= 0.0 {
        ((px * px + py * py).sqrt() - radius).abs()
    } else {
        dist(px, py, a.0 * radius, a.1 * radius).min(dist(px, py, b.0 * radius, b.1 * radius))
    }
}

/// Deckung eines Pixels am Abstand d (u = Entwurfseinheiten je Pixel)
fn cov(d: f32, u: f32) -> f32 {
    (0.5 - d / u).clamp(0.0, 1.0)
}

/// Weicher Schein, der mit dem Abstand abklingt
fn glow(d: f32, k: f32) -> f32 {
    let t = d.max(0.0) / k;
    1.0 / (1.0 + t * t)
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Farbe mit Deckkraft a über das (vormultiplizierte) Pixel legen
fn over(p: &mut [f32; 4], c: Rgb, a: f32) {
    let a = a.clamp(0.0, 1.0);
    for i in 0..3 {
        p[i] = c[i] * a + p[i] * (1.0 - a);
    }
    p[3] = a + p[3] * (1.0 - a);
}

/// Symbol in size × size Pixeln als RGBA (nicht vormultipliziert); Entwurf auf einem 256er-Raster
pub fn rgba(size: u32) -> Vec<u8> {
    let u = 256.0 / size as f32;
    // Striche nie dünner als gut ein Pixel – sonst verschwinden Prompt und Wellen bei 16 px
    let stroke = 5.5f32.max(0.65 * u);
    let small = size < 28;
    // Funkwellen zwischen 12° und 78° nach rechts oben
    const A: (f32, f32) = (0.97815, -0.20791);
    const B: (f32, f32) = (0.20791, -0.97815);
    let (wx, wy) = (194.0, 72.0);

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for j in 0..size {
        for i in 0..size {
            let (x, y) = ((i as f32 + 0.5) * u, (j as f32 + 0.5) * u);
            let mut p = [0.0f32; 4];

            // Grundfläche: Verlauf Blau → Indigo → Violett, Lichtschein oben links, heller Innenrand
            let bg = rrect(x, y, 12.0, 12.0, 244.0, 244.0, 54.0);
            let inside = cov(bg, u);
            let t = (x + y - 24.0) / 464.0;
            let base = if t < 0.5 { mix(hex(0x64748B), hex(0x334155), t * 2.0) } else { mix(hex(0x334155), hex(0x0F172A), t * 2.0 - 1.0) };
            over(&mut p, base, inside);
            let light = (1.0 - dist(x, y, 70.0, 40.0) / 190.0).max(0.0);
            over(&mut p, WHITE, 0.30 * light * light * inside);
            over(&mut p, WHITE, 0.22 * (inside - cov(bg + 3.0, u)) * (1.0 - y / 256.0));

            // Schatten unter Bildschirm und Fuß
            let shadow = rrect(x, y - 9.0, 30.0, 80.0, 186.0, 176.0, 14.0).min(rrect(x, y - 6.0, 72.0, 189.0, 144.0, 202.0, 6.5));
            over(&mut p, hex(0x0B0A2E), 0.38 * (1.0 - smooth(-8.0, 16.0, shadow)) * inside);

            // Ständer, Fuß, Rahmen
            over(&mut p, mix(hex(0x94A3B8), hex(0x64748B), (y - 168.0) / 24.0), cov(rrect(x, y, 96.0, 160.0, 120.0, 192.0, 3.0), u));
            over(&mut p, mix(hex(0xF8FAFC), hex(0xCBD5E1), (y - 189.0) / 13.0), cov(rrect(x, y, 72.0, 189.0, 144.0, 202.0, 6.5), u));
            over(&mut p, mix(WHITE, hex(0xCBD5E1), (y - 80.0) / 96.0), cov(rrect(x, y, 30.0, 80.0, 186.0, 176.0, 14.0), u));

            // Bildschirm mit Spiegelung
            let screen = cov(rrect(x, y, 40.0, 90.0, 176.0, 166.0, 8.0), u);
            over(&mut p, mix(hex(0x1E293B), hex(0x0B1120), (y - 90.0) / 76.0), screen);
            over(&mut p, WHITE, 0.07 * screen * cov(((x - 40.0) + (y - 90.0) * 0.75 - 64.0) / 1.25, u));

            // Prompt „>_“ mit Leuchten
            let chevron = seg(x, y, 58.0, 110.0, 80.0, 128.0).min(seg(x, y, 80.0, 128.0, 58.0, 146.0)) - stroke;
            let cursor = seg(x, y, 94.0, 146.0, 118.0, 146.0) - stroke;
            over(&mut p, hex(0x22D3EE), 0.55 * glow(chevron, 7.0) * screen);
            over(&mut p, hex(0xF97316), 0.45 * glow(cursor, 7.0) * screen);
            over(&mut p, hex(0xA5F3FC), cov(chevron, u));
            over(&mut p, hex(0xFDBA74), cov(cursor, u));

            // Funkwellen (klein nur eine)
            let dot = dist(x, y, wx, wy) - 9.0f32.max(0.9 * u);
            let waves = if small {
                arc(x, y, wx, wy, 34.0, A, B) - stroke
            } else {
                (arc(x, y, wx, wy, 25.0, A, B) - stroke).min(arc(x, y, wx, wy, 42.0, A, B) - stroke)
            };
            let signal = dot.min(waves);
            over(&mut p, hex(0xF97316), 0.35 * glow(signal, 8.0) * inside);
            over(&mut p, mix(hex(0xF97316), hex(0xFDBA74), dist(x, y, wx, wy) / 46.0), cov(signal, u));

            let a = p[3];
            let ch = |v: f32| if a > 0.0 { (v / a * 255.0 + 0.5).clamp(0.0, 255.0) as u8 } else { 0 };
            out.extend_from_slice(&[ch(p[0]), ch(p[1]), ch(p[2]), (a * 255.0 + 0.5) as u8]);
        }
    }
    out
}

/// Bild als Windows-DIB für Symbolressourcen: BITMAPINFOHEADER, BGRA von unten nach oben, dann die 1-Bit-Maske
pub fn dib(size: u32) -> Vec<u8> {
    let px = rgba(size);
    let s = size as usize;
    let mask_row = s.div_ceil(32) * 4;
    let mut d = Vec::with_capacity(40 + s * s * 4 + mask_row * s);
    for v in [40u32, size, size * 2] {
        d.extend(v.to_le_bytes());
    }
    d.extend(1u16.to_le_bytes());
    d.extend(32u16.to_le_bytes());
    for v in [0u32, (s * s * 4 + mask_row * s) as u32, 0, 0, 0, 0] {
        d.extend(v.to_le_bytes());
    }
    for y in (0..s).rev() {
        for x in 0..s {
            let i = (y * s + x) * 4;
            d.extend([px[i + 2], px[i + 1], px[i], px[i + 3]]);
        }
    }
    for y in (0..s).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..s {
            if px[(y * s + x) * 4 + 3] == 0 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        d.extend(row);
    }
    d
}

/// Symbol als PNG
pub fn png(size: u32) -> Vec<u8> {
    encode_png(&rgba(size), size, size)
}

/// RGBA-Bild als PNG (unkomprimiert gespeichert – kein Kompressor nötig)
pub fn encode_png(px: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity(px.len() + height as usize);
    for row in px.chunks(width as usize * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (n, b) in blocks.iter().enumerate() {
        z.push((n + 1 == blocks.len()) as u8);
        z.extend((b.len() as u16).to_le_bytes());
        z.extend((!(b.len() as u16)).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in &raw {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    z.extend(((s2 << 16) | s1).to_be_bytes());

    let mut ihdr = Vec::new();
    ihdr.extend(width.to_be_bytes());
    ihdr.extend(height.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", ihdr), (b"IDAT", z), (b"IEND", Vec::new())] {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(&data);
        let mut crc = !0u32;
        for &b in &out[start..] {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
            }
        }
        out.extend((!crc).to_be_bytes());
    }
    out
}
