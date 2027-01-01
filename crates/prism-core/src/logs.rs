use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub level: String,
    pub source: String,
    pub message: String,
}

#[derive(Clone)]
pub struct LogHub {
    inner: Arc<Mutex<LogInner>>,
    pub tx: broadcast::Sender<LogEntry>,
}

struct LogInner {
    next_seq: u64,
    ring: VecDeque<LogEntry>,
}

impl Default for LogHub {
    fn default() -> Self {
        Self::new()
    }
}

impl LogHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(Mutex::new(LogInner {
                next_seq: 1,
                ring: VecDeque::with_capacity(500),
            })),
            tx,
        }
    }

    pub fn push(&self, level: &str, source: &str, message: impl Into<String>) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let entry = {
            let mut inner = self.inner.lock().unwrap();
            let seq = inner.next_seq;
            inner.next_seq += 1;
            let e = LogEntry {
                seq,
                timestamp_ms: ts,
                level: level.to_string(),
                source: source.to_string(),
                message: message.into(),
            };
            inner.ring.push_back(e.clone());
            while inner.ring.len() > 500 {
                inner.ring.pop_front();
            }
            e
        };
        let _ = self.tx.send(entry);
    }

    pub fn recent(&self, limit: usize) -> Vec<LogEntry> {
        let inner = self.inner.lock().unwrap();
        let skip = inner.ring.len().saturating_sub(limit);
        inner.ring.iter().skip(skip).cloned().collect()
    }
}
