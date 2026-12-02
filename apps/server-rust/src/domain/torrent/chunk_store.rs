use std::collections::{HashMap, VecDeque};

/// Bounded LRU in-memory chunk store (default 512 MB cap, zero permanent video disk writes).
/// Protects pieces inside the active playback window `[protected_start, protected_end]`
/// from eviction whenever possible.
#[derive(Debug)]
pub struct BoundedChunkStore {
    max_bytes: usize,
    used_bytes: usize,
    chunks: HashMap<usize, Vec<u8>>,
    lru: VecDeque<usize>,
    protected_range: Option<(usize, usize)>,
    evictions: u64,
}

impl BoundedChunkStore {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            used_bytes: 0,
            chunks: HashMap::new(),
            lru: VecDeque::new(),
            protected_range: None,
            evictions: 0,
        }
    }

    pub fn set_protected_window(&mut self, start_piece: usize, end_piece: usize) {
        self.protected_range = Some((start_piece, end_piece));
    }

    pub fn put(&mut self, piece: usize, data: Vec<u8>) {
        if let Some(old) = self.chunks.remove(&piece) {
            self.used_bytes = self.used_bytes.saturating_sub(old.len());
            self.lru.retain(|&p| p != piece);
        }

        let needed = data.len();
        self.evict_until(needed);

        self.used_bytes = self.used_bytes.saturating_add(needed);
        self.chunks.insert(piece, data);
        self.lru.push_back(piece);
    }

    pub fn get(&mut self, piece: usize) -> Option<&[u8]> {
        if self.chunks.contains_key(&piece) {
            self.lru.retain(|&p| p != piece);
            self.lru.push_back(piece);
        }
        self.chunks.get(&piece).map(Vec::as_slice)
    }

    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.lru.clear();
        self.used_bytes = 0;
    }

    fn is_protected(&self, piece: usize) -> bool {
        self.protected_range
            .is_some_and(|(start, end)| piece >= start && piece <= end)
    }

    fn evict_until(&mut self, incoming: usize) {
        // Pass 1: evict oldest non-protected pieces.
        let mut attempts = self.lru.len();
        while self.used_bytes.saturating_add(incoming) > self.max_bytes && attempts > 0 {
            attempts -= 1;
            let Some(candidate) = self.lru.pop_front() else {
                break;
            };
            if self.is_protected(candidate) {
                self.lru.push_back(candidate);
                continue;
            }
            if let Some(removed) = self.chunks.remove(&candidate) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.len());
                self.evictions += 1;
            }
        }

        // Pass 2: if still over cap, evict oldest regardless of window to guarantee hard RAM cap.
        while self.used_bytes.saturating_add(incoming) > self.max_bytes {
            let Some(candidate) = self.lru.pop_front() else {
                break;
            };
            if let Some(removed) = self.chunks.remove(&candidate) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.len());
                self.evictions += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_hard_ram_cap_while_protecting_playback_window() {
        let mut store = BoundedChunkStore::new(100);
        store.set_protected_window(1, 2);

        store.put(0, vec![0u8; 40]);
        store.put(1, vec![1u8; 40]);
        store.put(2, vec![2u8; 40]); // must evict piece 0 (non-protected)

        assert!(store.used_bytes() <= 100);
        assert!(store.get(0).is_none());
        assert!(store.get(1).is_some());
        assert!(store.get(2).is_some());
        assert_eq!(store.evictions(), 1);
    }
}
