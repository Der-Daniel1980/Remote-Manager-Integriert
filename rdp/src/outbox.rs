//! Maus und Tasten auf dem Weg zum Server. Die Warteschlange von IronRDP ist begrenzt; ist sie bei träger Leitung voll, darf
//! ein Loslassen nicht verloren gehen – sonst bliebe die Taste auf dem Server gedrückt. Mausbewegungen dagegen veralten:
//! davon wartet immer nur die letzte.

use ironrdp_client::rdp::{RdpInputEvent, RdpInputSender};
use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use ironrdp_pdu::input::mouse::PointerFlags;
use smallvec::SmallVec;
use std::collections::VecDeque;

#[derive(Default)]
pub struct Outbox {
    tx: Option<RdpInputSender>,
    waiting: VecDeque<FastPathInputEvent>,
}

fn is_move(e: &FastPathInputEvent) -> bool {
    matches!(e, FastPathInputEvent::MouseEvent(m) if m.flags == PointerFlags::MOVE)
}

/// Mehr nimmt eine einzelne Nachricht nicht auf (FastPathInput::MAX_EVENTS)
const BATCH: usize = 200;

impl Outbox {
    pub fn open(&mut self, tx: RdpInputSender) {
        *self = Outbox { tx: Some(tx), waiting: VecDeque::new() };
    }

    pub fn close(&mut self) {
        *self = Outbox::default();
    }

    pub fn sender(&self) -> Option<&RdpInputSender> {
        self.tx.as_ref()
    }

    fn push(&mut self, e: FastPathInputEvent) {
        if is_move(&e) && self.waiting.back().is_some_and(is_move) {
            self.waiting.pop_back();
        }
        self.waiting.push_back(e);
    }

    pub fn send(&mut self, events: impl IntoIterator<Item = FastPathInputEvent>) {
        if self.tx.is_none() {
            return;
        }
        for e in events {
            self.push(e);
        }
        self.flush();
    }

    /// Liegt noch etwas an? Dann bald noch einmal aufrufen.
    pub fn flush(&mut self) -> bool {
        let Some(tx) = &self.tx else { return false };
        while !self.waiting.is_empty() {
            let Ok(slot) = tx.try_reserve() else { return true };
            let n = self.waiting.len().min(BATCH);
            slot.send(RdpInputEvent::FastPath(self.waiting.drain(..n).collect::<SmallVec<_>>()));
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_pdu::input::fast_path::KeyboardFlags;
    use ironrdp_pdu::input::mouse::MousePdu;

    fn mv(x: u16) -> FastPathInputEvent {
        FastPathInputEvent::MouseEvent(MousePdu { flags: PointerFlags::MOVE, number_of_wheel_rotation_units: 0, x_position: x, y_position: 0 })
    }
    fn key(code: u8) -> FastPathInputEvent {
        FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), code)
    }

    #[test]
    fn full_queue_keeps_keys_and_only_the_last_move() {
        let (tx, mut rx) = RdpInputSender::channel(1);
        let mut o = Outbox::default();
        o.open(tx);
        o.send([key(1)]);
        o.send([mv(1)]);
        o.send([mv(2), key(2)]);
        o.send([mv(3)]);
        o.send([mv(4)]);
        assert!(o.flush(), "wartet noch");
        assert!(matches!(rx.try_recv(), Ok(RdpInputEvent::FastPath(e)) if e[..] == [key(1)]));
        assert!(!o.flush());
        assert!(matches!(rx.try_recv(), Ok(RdpInputEvent::FastPath(e)) if e[..] == [mv(2), key(2), mv(4)]));
    }
}
