use std::{
    collections::HashMap,
    sync::{
        RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

/// What we remember about an agent run created by `connect`.
#[derive(Debug, Clone)]
pub struct Session {
    pub app: String,
    pub host: String,
    pub language: String,
    pub agent_version: String,
}

pub struct Sessions {
    next: AtomicU64,
    map: RwLock<HashMap<u64, Session>>,
}

impl Default for Sessions {
    fn default() -> Self {
        // Time-seeded so run ids from before a restart never collide with new ones;
        // old ids are then answered with 410 and the agent reconnects.
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(1);
        Sessions { next: AtomicU64::new(seed * 1000), map: RwLock::new(HashMap::new()) }
    }
}

impl Sessions {
    pub fn create(&self, s: Session) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.map.write().unwrap().insert(id, s);
        id
    }
    pub fn get(&self, id: u64) -> Option<Session> {
        self.map.read().unwrap().get(&id).cloned()
    }
    pub fn remove(&self, id: u64) {
        self.map.write().unwrap().remove(&id);
    }
    pub fn len(&self) -> usize {
        self.map.read().unwrap().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
