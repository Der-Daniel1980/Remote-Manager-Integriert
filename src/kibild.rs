//! Bildschirmfotos für Claude: verkleinern, packen und Bildkoordinaten zurückrechnen. Claude nennt Stellen immer in den Maßen des ganzen,
//! verkleinerten Bildes; deshalb hängt die Verkleinerung nur von der Größe des entfernten Bildschirms ab.

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use image::codecs::{jpeg::JpegEncoder, png::{CompressionType, FilterType, PngEncoder}};
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, Limits, RgbImage, imageops};

/// Größere Bilder verkleinert Claude selbst, und dann stimmten die genannten Stellen nicht mehr
const EDGE: f64 = 1568.0;
const PIXELS: f64 = 1_150_000.0;
/// Manche Programme nehmen Antworten nur bis 1 MB an; in Base64 wird aus drei Byte vier
const MOST_BYTES: usize = 700_000;

/// Verkleinerte Größe, höchstens 1:1
pub fn fit(w: usize, h: usize) -> (usize, usize) {
    let (fw, fh) = (w as f64, h as f64);
    let by = (EDGE / fw.max(fh)).min((PIXELS / (fw * fh)).sqrt()).min(1.0);
    (((fw * by) as usize).max(1), ((fh * by) as usize).max(1))
}

/// Stelle im verkleinerten Bild → Bildpunkt des entfernten Bildschirms (Mitte des Feldes). `None`: liegt außerhalb
pub fn to_screen(at: (i32, i32), screen: (usize, usize)) -> Option<(i32, i32)> {
    let small = fit(screen.0, screen.1);
    let one = |v: i32, small: usize, full: usize| (v >= 0 && (v as usize) < small).then(|| (((v as f64 + 0.5) * full as f64 / small as f64) as i32).min(full as i32 - 1));
    Some((one(at.0, small.0, screen.0)?, one(at.1, small.1, screen.1)?))
}

/// Ausschnitt in Maßen des verkleinerten Bildes → Bildpunkte des Bildschirms: x, y, Breite, Höhe
pub fn region(r: [i32; 4], screen: (usize, usize)) -> Option<[usize; 4]> {
    let small = fit(screen.0, screen.1);
    let (x0, y0) = to_screen((r[0], r[1]), screen)?;
    let end = |from: i32, len: i32, small: usize, full: usize| ((from.saturating_add(len) as f64 * full as f64 / small as f64) as usize).min(full);
    let (x1, y1) = (end(r[0], r[2], small.0, screen.0), end(r[1], r[3], small.1, screen.1));
    let (x0, y0) = (x0 as usize, y0 as usize);
    Some([x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1)])
}

/// Bild oder Ausschnitt ohne Deckkraft, auf [`fit`] verkleinert
fn small(rgba: &[u8], screen: (usize, usize), part: Option<[usize; 4]>) -> Option<RgbImage> {
    let [x, y, w, h] = part.unwrap_or([0, 0, screen.0, screen.1]);
    if w == 0 || h == 0 || x + w > screen.0 || y + h > screen.1 || rgba.len() < screen.0 * screen.1 * 4 {
        return None;
    }
    let mut rgb = Vec::with_capacity(w * h * 3);
    for row in y..y + h {
        let from = (row * screen.0 + x) * 4;
        rgb.extend(rgba[from..from + w * 4].chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    }
    let mut img = RgbImage::from_raw(w as u32, h as u32, rgb)?;
    let size = fit(w, h);
    if size != (w, h) {
        img = imageops::resize(&img, size.0 as u32, size.1 as u32, imageops::FilterType::Triangle);
    }
    Some(img)
}

/// Ganzes Bild für das Fenster „Zusehen“, schnell gepackt; Gegenstück ist [`unpack`]
pub fn sight(rgba: &[u8], screen: (usize, usize)) -> Option<String> {
    let img = small(rgba, screen, None)?;
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 85).write_image(&img, img.width(), img.height(), ExtendedColorType::Rgb8).ok()?;
    Some(B64.encode(&out))
}

/// Größe und RGB
pub fn unpack(data: &str) -> Option<([usize; 2], Vec<u8>)> {
    let mut r = ImageReader::with_format(std::io::Cursor::new(B64.decode(data).ok()?), ImageFormat::Jpeg);
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(EDGE as u32), Some(EDGE as u32));
    r.limits(limits);
    let img = r.decode().ok()?.into_rgb8();
    Some(([img.width() as usize, img.height() as usize], img.into_raw()))
}

/// Bild oder Ausschnitt packen: verlustfrei, wenn es klein genug bleibt. Zurück kommen Art, Base64 und Größe.
pub fn pack(rgba: &[u8], screen: (usize, usize), part: Option<[usize; 4]>) -> Option<(String, String, (usize, usize))> {
    let img = small(rgba, screen, part)?;
    let (sw, sh, color) = (img.width(), img.height(), ExtendedColorType::Rgb8);
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive).write_image(&img, sw, sh, color).ok()?;
    let mut kind = "image/png";
    for quality in [90, 75, 50] {
        if out.len() <= MOST_BYTES {
            break;
        }
        out.clear();
        kind = "image/jpeg";
        JpegEncoder::new_with_quality(&mut out, quality).write_image(&img, sw, sh, color).ok()?;
    }
    Some((kind.into(), B64.encode(&out), (sw as usize, sh as usize)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_match_the_screen() {
        assert_eq!(fit(1280, 800), (1280, 800));
        for screen in [(1280, 800), (1920, 1080), (3840, 2160), (1080, 1920), (7680, 1080)] {
            let (w, h) = fit(screen.0, screen.1);
            assert!(w.max(h) <= 1568 && w * h <= 1_150_000, "{screen:?}");
            assert!(to_screen((w as i32, 0), screen).is_none() && to_screen((-1, 0), screen).is_none());
            let (x, y) = to_screen((w as i32 - 1, h as i32 - 1), screen).unwrap();
            let step = (screen.0 / w + 1) as i32;
            assert!(x < screen.0 as i32 && y < screen.1 as i32 && x > screen.0 as i32 - 1 - step && y > screen.1 as i32 - 1 - step);
        }
        assert_eq!(to_screen((7, 9), (1280, 800)), Some((7, 9)));
        assert_eq!(region([0, 0, 9999, 9999], (1280, 800)), Some([0, 0, 1280, 800]));
        assert!(region([5000, 0, 10, 10], (1280, 800)).is_none());
        let [x, y, w, h] = region([100, 100, 200, 100], (3840, 2160)).unwrap();
        assert!(x + w <= 3840 && y + h <= 2160 && w > 400 && h > 200);
    }

    #[test]
    fn pictures_stay_small() {
        let noise = |w: usize, h: usize| {
            let mut n = 1u32;
            (0..w * h * 4).map(|_| { n = n.wrapping_mul(1664525).wrapping_add(1013904223); (n >> 24) as u8 }).collect::<Vec<u8>>()
        };
        let (kind, data, size) = pack(&vec![200; 1920 * 1080 * 4], (1920, 1080), None).unwrap();
        assert!(kind == "image/png" && size == fit(1920, 1080) && data.len() < 100_000);
        let (kind, data, _) = pack(&noise(1280, 800), (1280, 800), None).unwrap();
        assert!(kind == "image/jpeg" && data.len() < 1_600_000);
        assert_eq!(pack(&vec![0; 100 * 50 * 4], (100, 50), Some([10, 10, 20, 30])).unwrap().2, (20, 30));
        // Für den Zuschauer: hin und zurück, Farben ungefähr gleich
        let mut two = [200u8, 30, 30, 255].repeat(1920 * 1080);
        two[..1920 * 540 * 4].copy_from_slice(&[20u8, 40, 220, 255].repeat(1920 * 540));
        let (size, rgb) = unpack(&sight(&two, (1920, 1080)).unwrap()).unwrap();
        assert!((size[0], size[1]) == fit(1920, 1080) && rgb.len() == size[0] * size[1] * 3);
        assert!(rgb[2] > 200 && rgb[0] < 40 && rgb[rgb.len() - 3] > 180 && rgb[rgb.len() - 1] < 50, "{:?}", &rgb[..3]);
        assert!(unpack("kein Bild").is_none() && unpack("AAAA").is_none() && sight(&[0; 16], (100, 50)).is_none());
        assert!(pack(&[0; 16], (100, 50), None).is_none() && pack(&vec![0; 100 * 50 * 4], (100, 50), Some([90, 0, 20, 10])).is_none());
    }
}
