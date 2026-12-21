use std::time::{Duration, Instant};

/// Simple floating-point token bucket rate limiter.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    tokens: f64,
    capacity: f64,
    refill_per_sec: f64,
    last_refill: Instant,
    last_seen: Instant,
}

impl TokenBucket {
    pub fn new(refill_per_sec: f64, capacity: f64, now: Instant) -> Self {
        Self {
            tokens: capacity,
            capacity,
            refill_per_sec,
            last_refill: now,
            last_seen: now,
        }
    }

    pub fn allow(&mut self, cost: f64, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last_refill).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        self.last_refill = now;
        self.last_seen = now;

        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            false
        }
    }

    pub fn is_stale(&self, now: Instant, max_idle: Duration) -> bool {
        now.saturating_duration_since(self.last_seen) > max_idle
    }
}

#[derive(Debug)]
struct IpBuckets {
    control: TokenBucket,
    list_rooms: TokenBucket,
}

#[derive(Debug)]
pub struct RateLimiter {
    ips: std::collections::HashMap<std::net::IpAddr, IpBuckets>,
    max_control_pps: f64,
    control_burst: f64,
    max_list_pps: f64,
    list_burst: f64,
}

impl RateLimiter {
    pub fn new(
        max_control_pps: f64,
        control_burst: f64,
        max_list_pps: f64,
        list_burst: f64,
    ) -> Self {
        Self {
            ips: std::collections::HashMap::new(),
            max_control_pps,
            control_burst,
            max_list_pps,
            list_burst,
        }
    }

    pub fn allow_control(&mut self, ip: std::net::IpAddr, now: Instant) -> bool {
        let entry = self.entry_mut(ip, now);
        entry.control.allow(1.0, now)
    }

    pub fn allow_list_rooms(&mut self, ip: std::net::IpAddr, now: Instant) -> bool {
        let entry = self.entry_mut(ip, now);
        entry.list_rooms.allow(1.0, now)
    }

    fn entry_mut(&mut self, ip: std::net::IpAddr, now: Instant) -> &mut IpBuckets {
        // Guard against unbounded map growth under spoofed source IP floods.
        if self.ips.len() >= 16_384 && !self.ips.contains_key(&ip) {
            self.cleanup(now, Duration::from_secs(30));
        }
        let max_control_pps = self.max_control_pps;
        let control_burst = self.control_burst;
        let max_list_pps = self.max_list_pps;
        let list_burst = self.list_burst;
        self.ips.entry(ip).or_insert_with(|| IpBuckets {
            control: TokenBucket::new(max_control_pps, control_burst, now),
            list_rooms: TokenBucket::new(max_list_pps, list_burst, now),
        })
    }

    pub fn cleanup(&mut self, now: Instant, max_idle: Duration) {
        self.ips.retain(|_, b| {
            !b.control.is_stale(now, max_idle) || !b.list_rooms.is_stale(now, max_idle)
        });
    }
}
