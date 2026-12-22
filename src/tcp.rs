use std::collections::HashMap;
type Counters = HashMap<(u32, u64), u64>;
// Shared sockets are counted once. Never save endpoints or payloads.
fn counters(text: &str) -> Counters {
    let mut out = Counters::new();
    for line in text.lines() {
        let Some(pid) = line
            .split(",pid=")
            .skip(1)
            .filter_map(|v| v.split_once(',')?.0.parse::<u32>().ok())
            .min()
        else {
            continue;
        };
        let field = |key: &str| {
            line.split_ascii_whitespace()
                .find_map(|v| v.strip_prefix(key)?.parse::<u64>().ok())
        };
        let Some(inode) = field("ino:") else { continue };
        out.insert(
            (pid, inode),
            field("bytes_received:")
                .unwrap_or(0)
                .saturating_add(field("bytes_sent:").unwrap_or(0)),
        );
    }
    out
}
#[derive(Default)]
pub struct Tcp {
    prev: Option<Counters>,
    at: Option<std::time::Instant>,
    last: Option<HashMap<u32, f64>>,
}
impl Tcp {
    pub fn sample(&mut self, dt: f64) -> Option<HashMap<u32, f64>> {
        let now = std::time::Instant::now();
        if self
            .at
            .is_some_and(|t| now.duration_since(t).as_secs_f64() < 1.0)
        {
            return self.last.clone();
        }
        let elapsed = self
            .at
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(dt);
        self.at = Some(now);
        let next =
            crate::data::command(&["0.6", "/usr/bin/ss", "-OtinpeH", "state", "established"])
                .map(|s| counters(&s));
        let rates = self.update(next, elapsed);
        self.last = rates.clone();
        rates
    }
    fn update(&mut self, next: Option<Counters>, dt: f64) -> Option<HashMap<u32, f64>> {
        let old = std::mem::replace(&mut self.prev, next)?;
        let mut rates = HashMap::new();
        for (&key, &n) in self.prev.as_ref()? {
            if let Some(prev) = old.get(&key) {
                *rates.entry(key.0).or_default() += n.saturating_sub(*prev) as f64 / dt.max(0.01);
            }
        }
        Some(rates)
    }
}
#[test]
fn tcp_deltas() {
    let mut t = Tcp::default();
    let a = "users:((x,pid=7,fd=4),(y,pid=9,fd=1)) ino:55 bytes_sent:12 bytes_received:90";
    assert!(t.update(Some(counters(a)), 1.).is_none());
    let b = format!(
        "{}\nusers:((z,pid=7,fd=3)) ino:67 bytes_sent:500",
        a.replace("12", "42")
    );
    assert_eq!(
        t.update(Some(counters(&b)), 2.),
        Some(HashMap::from([(7, 15.)]))
    );
    assert!(t.update(None, 1.).is_none());
    assert!(t.update(Some(counters(a)), 1.).is_none());
}
