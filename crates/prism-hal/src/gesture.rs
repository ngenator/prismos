use crate::types::Gesture;

/// Reusable trajectory-based gesture recognizer shared by `LinuxEvdevInput` and tests.
#[derive(Debug, Clone)]
pub struct GestureRecognizer {
    active: bool,
    start_x: f32,
    start_y: f32,
    last_x: f32,
    last_y: f32,
    start_ms: u64,
    max_contacts: u8,
    last_tap_ms: Option<u64>,
    pending_single_tap_ms: Option<u64>,
}

impl Default for GestureRecognizer {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureRecognizer {
    pub fn new() -> Self {
        Self {
            active: false,
            start_x: 0.0,
            start_y: 0.0,
            last_x: 0.0,
            last_y: 0.0,
            start_ms: 0,
            max_contacts: 0,
            last_tap_ms: None,
            pending_single_tap_ms: None,
        }
    }

    pub fn touch_down(&mut self, x: f32, y: f32, contacts: u8, now_ms: u64) {
        if !self.active {
            self.active = true;
            self.start_x = x;
            self.start_y = y;
            self.last_x = x;
            self.last_y = y;
            self.start_ms = now_ms;
            self.max_contacts = contacts.max(1);
        } else {
            self.last_x = x;
            self.last_y = y;
            self.max_contacts = self.max_contacts.max(contacts);
        }
    }

    pub fn touch_move(&mut self, x: f32, y: f32, contacts: u8) {
        if self.active {
            self.last_x = x;
            self.last_y = y;
            self.max_contacts = self.max_contacts.max(contacts);
        }
    }

    pub fn touch_up(&mut self, now_ms: u64) -> Option<Gesture> {
        if !self.active {
            return None;
        }
        self.active = false;
        let dx = self.last_x - self.start_x;
        let dy = self.last_y - self.start_y;
        let dist_sq = dx * dx + dy * dy;
        let dur = now_ms.saturating_sub(self.start_ms);

        // Swipe threshold in normalized touchpad coords (0..1000) or pixels (> 45 px).
        if dy > 45.0 && dy.abs() > dx.abs() * 0.9 {
            self.pending_single_tap_ms = None;
            self.last_tap_ms = None;
            return Some(Gesture::SwipeDown);
        }
        if dx.abs() > 45.0 && dx.abs() >= dy.abs() {
            self.pending_single_tap_ms = None;
            self.last_tap_ms = None;
            return if dx > 0.0 {
                Some(Gesture::SwipeForward)
            } else {
                Some(Gesture::SwipeBackward)
            };
        }

        if dist_sq < 35.0 * 35.0 {
            if self.max_contacts >= 2 {
                self.pending_single_tap_ms = None;
                self.last_tap_ms = None;
                return Some(Gesture::TwoFingerTap);
            }
            if dur >= 600 {
                self.pending_single_tap_ms = None;
                self.last_tap_ms = None;
                return Some(Gesture::LongPress);
            }
            if let Some(prev) = self.last_tap_ms {
                if now_ms.saturating_sub(prev) <= 320 {
                    self.last_tap_ms = None;
                    self.pending_single_tap_ms = None;
                    return Some(Gesture::DoubleTap);
                }
            }
            self.last_tap_ms = Some(now_ms);
            self.pending_single_tap_ms = Some(now_ms);
        }
        None
    }

    /// Flush delayed single tap once the double-tap window expires.
    pub fn poll(&mut self, now_ms: u64) -> Option<Gesture> {
        if let Some(tap_ms) = self.pending_single_tap_ms {
            if now_ms.saturating_sub(tap_ms) > 320 {
                self.pending_single_tap_ms = None;
                return Some(Gesture::Tap);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_swipes_and_taps() {
        let mut rec = GestureRecognizer::new();
        rec.touch_down(100.0, 50.0, 1, 10);
        rec.touch_move(220.0, 52.0, 1);
        assert_eq!(rec.touch_up(120), Some(Gesture::SwipeForward));

        rec.touch_down(200.0, 50.0, 1, 200);
        rec.touch_move(100.0, 50.0, 1);
        assert_eq!(rec.touch_up(310), Some(Gesture::SwipeBackward));

        rec.touch_down(100.0, 20.0, 1, 400);
        rec.touch_move(102.0, 120.0, 1);
        assert_eq!(rec.touch_up(500), Some(Gesture::SwipeDown));

        rec.touch_down(100.0, 50.0, 2, 700);
        assert_eq!(rec.touch_up(760), Some(Gesture::TwoFingerTap));

        rec.touch_down(100.0, 50.0, 1, 900);
        assert_eq!(rec.touch_up(1650), Some(Gesture::LongPress));

        rec.touch_down(100.0, 50.0, 1, 2000);
        assert_eq!(rec.touch_up(2050), None);
        assert_eq!(rec.poll(2400), Some(Gesture::Tap));

        rec.touch_down(100.0, 50.0, 1, 3000);
        assert_eq!(rec.touch_up(3040), None);
        rec.touch_down(102.0, 50.0, 1, 3180);
        assert_eq!(rec.touch_up(3220), Some(Gesture::DoubleTap));
    }
}
