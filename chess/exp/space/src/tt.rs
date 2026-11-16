// Transposition table: fixed-size array of 16-byte entries, always-replace on
// new searches, depth-preferred otherwise.
use crate::board::Move;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bound {
    Exact,
    Lower,
    Upper,
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub key: u64,
    pub best: Move,
    pub score: i32,
    pub depth: u8,
    pub bound: u8,
    pub age: u8,
}

pub struct Tt {
    entries: Vec<Entry>,
    mask: usize,
    pub generation: u8,
}

const EMPTY: Entry = Entry {
    key: 0,
    best: 0,
    score: 0,
    depth: 0,
    bound: 0,
    age: 0,
};

impl Entry {
    #[inline]
    pub fn bound(&self) -> Bound {
        match self.bound {
            1 => Bound::Exact,
            2 => Bound::Lower,
            _ => Bound::Upper,
        }
    }
}

impl Tt {
    pub fn new(mb: usize) -> Tt {
        let bytes = mb.max(1) * 1024 * 1024;
        let count = (bytes / std::mem::size_of::<Entry>()).next_power_of_two() / 2;
        let count = count.max(1024);
        Tt {
            entries: vec![EMPTY; count],
            mask: count - 1,
            generation: 0,
        }
    }

    #[inline]
    // `ply` is needed to undo the mate-score adjustment applied in `store`.
    // Storing `score + ply` and probing without subtracting made mate scores
    // drift upward on every iterative-deepening pass until an ordinary
    // evaluation (a few pawns) was reported as "mate 2". Both sides must agree.
    pub fn probe(&self, key: u64, ply: u8) -> Option<Entry> {
        let mut e = self.entries[key as usize & self.mask];
        if e.key != key || e.bound == 0 {
            return None;
        }
        if e.score > crate::search::MATE_IN_MAX {
            e.score -= ply as i32;
        } else if e.score < -crate::search::MATE_IN_MAX {
            e.score += ply as i32;
        }
        Some(e)
    }

    #[inline]
    pub fn store(&mut self, key: u64, depth: i32, score: i32, bound: Bound, best: Move, ply: u8) {
        let idx = key as usize & self.mask;
        let existing = self.entries[idx];
        // depth-preferred replacement, but always take the slot if key differs
        if existing.key == key && existing.bound != 0 && (existing.depth as i32) > depth && existing.age == self.generation {
            return;
        }
        // Store mate scores relative to this node so they stay valid elsewhere.
        // `probe` subtracts the same offset. Keep the adjustment inside the
        // representable mate range: a value that is not a real mate must never
        // become one by adding `ply`.
        let score = if score > crate::search::MATE_IN_MAX {
            (score + ply as i32).min(crate::search::MATE)
        } else if score < -crate::search::MATE_IN_MAX {
            (score - ply as i32).max(-crate::search::MATE)
        } else {
            score
        };
        let bound_byte = match bound {
            Bound::Exact => 1,
            Bound::Lower => 2,
            Bound::Upper => 3,
        };
        self.entries[idx] = Entry {
            key,
            best,
            score,
            depth: depth.clamp(0, 255) as u8,
            bound: bound_byte,
            age: self.generation,
        };
    }

    pub fn new_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    #[allow(dead_code)]
    pub fn hashfull(&self) -> u32 {
        let sample = 1000.min(self.entries.len());
        let used = self.entries[..sample].iter().filter(|e| e.bound != 0).count();
        (used * 1000 / sample.max(1)) as u32
    }

    pub fn clear(&mut self) {
        for e in self.entries.iter_mut() {
            *e = EMPTY;
        }
    }
}
