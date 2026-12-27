//! Contrôle de congestion : le PC accuse réception de chaque image décodée,
//! donc l'âge de la plus vieille image en attente mesure le retard réel.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Au-delà, le Wi-Fi ne suit plus : on baisse le débit.
const LATE: Duration = Duration::from_millis(150);
/// Au-delà, on jette des images plutôt que d'afficher du passé.
const STALLED: Duration = Duration::from_millis(500);
const DOWN_EVERY: Duration = Duration::from_millis(600);
const UP_EVERY: Duration = Duration::from_secs(2);

pub struct RateControl {
    target: u32,
    current: u32,
    adaptive: bool,
    in_flight: VecDeque<(u64, Instant)>,
    last_change: Instant,
}

impl RateControl {
    pub fn new(target: u32, adaptive: bool, now: Instant) -> Self {
        Self { target, current: target, adaptive, in_flight: VecDeque::new(), last_change: now }
    }

    pub fn set_target(&mut self, target: u32, adaptive: bool, now: Instant) {
        if target != self.target || adaptive != self.adaptive {
            (self.target, self.current, self.adaptive, self.last_change) = (target, target, adaptive, now);
        }
    }

    pub fn current(&self) -> u32 {
        self.current
    }

    pub fn on_sent(&mut self, seq: u64, now: Instant) {
        self.in_flight.push_back((seq, now));
    }

    pub fn on_ack(&mut self, seq: u64) {
        while self.in_flight.front().is_some_and(|(s, _)| *s <= seq) {
            self.in_flight.pop_front();
        }
    }

    pub fn delay(&self, now: Instant) -> Duration {
        self.in_flight.front().map_or(Duration::ZERO, |(_, t)| now.saturating_duration_since(*t))
    }

    pub fn stalled(&self, now: Instant) -> bool {
        self.delay(now) > STALLED
    }

    pub fn drained(&self) -> bool {
        self.in_flight.is_empty()
    }

    /// Ajuste le débit ; renvoie la nouvelle valeur si elle a changé.
    pub fn update(&mut self, now: Instant) -> Option<u32> {
        if !self.adaptive {
            return None;
        }
        let since = now.saturating_duration_since(self.last_change);
        let next = if self.delay(now) > LATE && since > DOWN_EVERY {
            (self.current * 7 / 10).max(self.target.min(800))
        } else if self.delay(now) < LATE / 2 && since > UP_EVERY {
            (self.current + (self.target / 10).max(100)).min(self.target)
        } else {
            return None;
        };
        self.last_change = now;
        (next != self.current).then(|| {
            self.current = next;
            next
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slows_down_then_recovers() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut r = RateControl::new(10_000, true, t0);
        r.on_sent(1, ms(700));
        assert_eq!(r.update(ms(750)), None);
        assert_eq!(r.update(ms(900)), Some(7_000));
        assert_eq!(r.update(ms(1000)), None, "pas deux baisses d'affilée");
        assert!(r.stalled(ms(1300)));
        r.on_ack(1);
        assert!(r.drained());
        let mut now = 1000;
        while r.current() < 10_000 {
            now += 2100;
            r.update(ms(now));
            assert!(now < 60_000);
        }
        assert_eq!(r.current(), 10_000);
    }

    #[test]
    fn fixed_bitrate_never_moves() {
        let t0 = Instant::now();
        let mut r = RateControl::new(10_000, false, t0);
        r.on_sent(1, t0);
        assert_eq!(r.update(t0 + Duration::from_secs(5)), None);
    }

    #[test]
    fn never_goes_below_floor() {
        let t0 = Instant::now();
        let mut r = RateControl::new(3_000, true, t0);
        r.on_sent(1, t0);
        for i in 1..50 {
            r.update(t0 + Duration::from_secs(i));
        }
        assert_eq!(r.current(), 800);
    }
}
