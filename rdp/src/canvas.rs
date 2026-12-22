//! Bild der Sitzung. IronRDP liefert nur geänderte Bereiche; hier entsteht daraus das ganze Bild, und die Oberfläche holt sich
//! wiederum nur, was sich seit dem letzten Mal geändert hat. So bleibt der Speicher begrenzt, auch wenn das Fenster gerade
//! nichts zeichnet, und mehrere Änderungen derselben Stelle kosten nur eine Übertragung an die Grafikkarte.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Area {
    fn size(&self) -> usize {
        self.w * self.h
    }
    fn contains(&self, o: &Area) -> bool {
        o.x >= self.x && o.y >= self.y && o.x + o.w <= self.x + self.w && o.y + o.h <= self.y + self.h
    }
    fn join(&self, o: &Area) -> Area {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Area { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y }
    }
}

/// Geänderter Ausschnitt; ein Bildpunkt ist RGBA in dieser Reihenfolge im Speicher, immer deckend
#[derive(Debug, PartialEq)]
pub struct Patch {
    pub area: Area,
    pub pixels: Vec<u32>,
    /// Größe des ganzen Bildes
    pub full: (usize, usize),
}

#[derive(Default)]
pub struct Canvas {
    w: usize,
    h: usize,
    pixels: Vec<u32>,
    dirty: Vec<Area>,
}

/// So viele einzelne Bereiche werden höchstens gemerkt, danach gilt das Rechteck darum
const MOST: usize = 48;

/// `0x00RRGGBB` → RGBA im Speicher
const fn rgba(p: u32) -> u32 {
    u32::from_le_bytes([(p >> 16) as u8, (p >> 8) as u8, p as u8, 255])
}

impl Canvas {
    pub fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    fn whole(&self) -> Area {
        Area { x: 0, y: 0, w: self.w, h: self.h }
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        if (w, h) != (self.w, self.h) {
            (self.w, self.h) = (w, h);
            self.pixels.clear();
            self.pixels.resize(w * h, rgba(0));
            self.dirty = vec![self.whole()];
        }
    }

    /// Bereich aus dicht gepackten `0x00RRGGBB`-Bildpunkten übernehmen; Unpassendes wird verworfen
    pub fn put(&mut self, area: Area, from: &[u32]) {
        if area.size() == 0 || from.len() != area.size() || !self.whole().contains(&area) {
            return;
        }
        for (row, line) in from.chunks_exact(area.w).enumerate() {
            let at = (area.y + row) * self.w + area.x;
            for (to, p) in self.pixels[at..at + area.w].iter_mut().zip(line) {
                *to = rgba(*p);
            }
        }
        self.mark(area);
    }

    fn mark(&mut self, area: Area) {
        if self.dirty.iter().any(|d| d.contains(&area)) {
            return;
        }
        self.dirty.retain(|d| !area.contains(d));
        self.dirty.push(area);
        if self.dirty.len() > MOST {
            self.collapse();
        }
    }

    fn collapse(&mut self) {
        if let Some(all) = self.dirty.iter().copied().reduce(|a, b| a.join(&b)) {
            self.dirty = vec![all];
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty.is_empty()
    }

    /// Beim nächsten [`Self::take`] das ganze Bild liefern
    pub fn redraw(&mut self) {
        if self.w * self.h > 0 {
            self.dirty = vec![self.whole()];
        }
    }

    /// Alles, was sich seit dem letzten Aufruf geändert hat
    pub fn take(&mut self) -> Vec<Patch> {
        let sum: usize = self.dirty.iter().map(Area::size).sum();
        if self.dirty.iter().copied().reduce(|a, b| a.join(&b)).is_some_and(|all| all.size() <= sum) {
            self.collapse(); // überlappende Bereiche: zusammen kleiner als einzeln
        }
        let full = (self.w, self.h);
        std::mem::take(&mut self.dirty)
            .into_iter()
            .map(|area| {
                let mut pixels = Vec::with_capacity(area.size());
                for y in area.y..area.y + area.h {
                    pixels.extend_from_slice(&self.pixels[y * self.w + area.x..][..area.w]);
                }
                Patch { area, pixels, full }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn a(x: usize, y: usize, w: usize, h: usize) -> Area {
        Area { x, y, w, h }
    }

    #[test]
    fn only_changes_are_delivered() {
        let mut c = Canvas::default();
        assert!(c.take().is_empty());
        c.resize(8, 4);
        let first = c.take();
        assert_eq!((first.len(), first[0].area, first[0].full), (1, a(0, 0, 8, 4), (8, 4)));
        assert_eq!(first[0].pixels[0].to_le_bytes(), [0, 0, 0, 255]);
        assert!(c.take().is_empty() && !c.is_dirty());
        c.put(a(2, 1, 2, 2), &[0x112233, 0xFF0000, 0x00FF00, 0x0000FF]);
        let p = c.take();
        assert_eq!((p.len(), p[0].area), (1, a(2, 1, 2, 2)));
        assert_eq!(p[0].pixels.iter().map(|p| p.to_le_bytes()).collect::<Vec<_>>(), [[0x11, 0x22, 0x33, 255], [255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
        c.redraw();
        let all = c.take();
        assert_eq!(all[0].pixels[8 + 2].to_le_bytes(), [0x11, 0x22, 0x33, 255], "liegt an der richtigen Stelle");
    }

    #[test]
    fn overlapping_changes_are_joined() {
        let mut c = Canvas::default();
        c.resize(100, 100);
        c.take();
        // weit auseinander: zwei kleine Bereiche statt des großen Rechtecks darum
        c.put(a(0, 0, 2, 2), &[1; 4]);
        c.put(a(98, 98, 2, 2), &[1; 4]);
        assert_eq!(c.take().len(), 2);
        // enthalten bzw. überdeckt
        c.put(a(10, 10, 4, 4), &[1; 16]);
        c.put(a(11, 11, 2, 2), &[2; 4]);
        c.put(a(8, 8, 10, 10), &[3; 100]);
        assert_eq!(c.take().iter().map(|p| p.area).collect::<Vec<_>>(), [a(8, 8, 10, 10)]);
        // viele: ein Rechteck
        for i in 0..=MOST {
            c.put(a(i, 2 * i, 1, 1), &[1]);
        }
        assert_eq!(c.take().len(), 1);
    }

    #[test]
    fn nonsense_from_the_server_is_ignored() {
        let mut c = Canvas::default();
        c.put(a(0, 0, 1, 1), &[1]);
        c.resize(4, 4);
        c.take();
        c.put(a(3, 3, 2, 1), &[1; 2]);
        c.put(a(0, 0, 2, 2), &[1; 3]);
        c.put(a(0, 0, 0, 0), &[]);
        assert!(!c.is_dirty());
    }
}
