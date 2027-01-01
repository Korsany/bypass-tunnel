//! Native Tunnel Puzzle port matching Android's TunnelPuzzleView.kt.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;

pub const N: u8 = 1;
pub const E: u8 = 2;
pub const S: u8 = 4;
pub const W: u8 = 8;

fn rotate(mask: u8) -> u8 {
    ((mask << 1) | (mask >> 3)) & 15
}

/// Deterministic PRNG so the same level always generates the same board.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() as usize) % n
        }
    }
    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.range(i + 1);
            slice.swap(i, j);
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Save {
    pub level: i32,
    pub tokens: i32,
}

impl Default for Save {
    fn default() -> Self {
        Self { level: 1, tokens: 0 }
    }
}

fn save_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BYPASS_CONFIG_DIR") {
        return Some(PathBuf::from(p).join("puzzle.json"));
    }
    if cfg!(windows) {
        return Some(PathBuf::from(std::env::var_os("APPDATA")?).join("bypass-tunnel/puzzle.json"));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("bypass-tunnel/puzzle.json"))
}

pub fn load_save() -> Save {
    let Some(path) = save_path() else {
        return Save::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Save>(&s).ok())
        .map(|s| Save { level: s.level.max(1), tokens: s.tokens.max(0) })
        .unwrap_or_default()
}

pub fn store_save(save: &Save) {
    let Some(path) = save_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(save) {
        let _ = std::fs::write(path, json);
    }
}

pub struct Board {
    pub size: usize,
    pub tiles: Vec<u8>,
    pub lit: Vec<bool>,
    pub solved: bool,
    pub awarded: bool,
}

impl Board {
    pub fn load(level: i32) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static COUNTER: AtomicU64 = AtomicU64::new(1);

        let lvl = level.max(1);
        let size = if lvl <= 3 { 4 } else if lvl <= 10 { 5 } else { 6 };
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        let ctr = COUNTER.fetch_add(1, Ordering::Relaxed);
        let seed = nanos
            ^ (lvl as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
            ^ ctr.wrapping_mul(0x94D0_49BB_1331_11EB);
        let mut rng = Rng(if seed == 0 { 1337 } else { seed });
        let path = build_path(size, &mut rng);

        let mut tiles = vec![0u8; size * size];
        for t in &mut tiles {
            *t = if rng.range(2) == 0 { N | S } else { N | E };
        }
        let mut non_path: Vec<usize> = (0..size * size).filter(|c| !path.contains(c)).collect();
        rng.shuffle(&mut non_path);
        for &c in non_path.iter().take(size.saturating_sub(2)) {
            tiles[c] = 0;
        }
        for (i, &cell) in path.iter().enumerate() {
            let from = if i == 0 { W } else { side(size, cell, path[i - 1]) };
            let to = if i == path.len() - 1 { E } else { side(size, cell, path[i + 1]) };
            tiles[cell] = from | to;
        }

        let mut b = Self {
            size,
            tiles,
            lit: vec![false; size * size],
            solved: false,
            awarded: false,
        };
        for _ in 0..8 {
            for t in &mut b.tiles {
                let turns = rng.range(4);
                for _ in 0..turns {
                    *t = rotate(*t);
                }
            }
            if !b.trace() {
                break;
            }
        }
        b.solved = b.trace();
        b
    }

    pub fn tap(&mut self, index: usize) -> bool {
        if index >= self.tiles.len() || self.tiles[index] == 0 || self.solved {
            return false;
        }
        self.tiles[index] = rotate(self.tiles[index]);
        self.solved = self.trace();
        self.solved
    }

    pub fn trace(&mut self) -> bool {
        let total = self.size * self.size;
        self.lit.clear();
        self.lit.resize(total, false);
        if total == 0 || self.tiles[0] & W == 0 {
            return false;
        }
        let mut q = VecDeque::new();
        self.lit[0] = true;
        q.push_back(0usize);
        while let Some(cell) = q.pop_front() {
            for dir in [N, E, S, W] {
                if self.tiles[cell] & dir == 0 {
                    continue;
                }
                let Some(next) = neighbour(self.size, cell, dir) else {
                    continue;
                };
                let back = rotate(rotate(dir));
                if !self.lit[next] && (self.tiles[next] & back != 0) {
                    self.lit[next] = true;
                    q.push_back(next);
                }
            }
        }
        self.lit[total - 1] && (self.tiles[total - 1] & E != 0)
    }
}

fn neighbour(size: usize, cell: usize, dir: u8) -> Option<usize> {
    let x = cell % size;
    let y = cell / size;
    match dir {
        N => (y > 0).then(|| cell - size),
        S => (y + 1 < size).then(|| cell + size),
        W => (x > 0).then(|| cell - 1),
        _ => (x + 1 < size).then(|| cell + 1),
    }
}

fn side(size: usize, from: usize, to: usize) -> u8 {
    for dir in [N, E, S, W] {
        if neighbour(size, from, dir) == Some(to) {
            return dir;
        }
    }
    E
}

fn build_path(size: usize, rng: &mut Rng) -> Vec<usize> {
    fn walk(size: usize, cell: usize, seen: &mut [bool], path: &mut Vec<usize>, rng: &mut Rng) -> bool {
        seen[cell] = true;
        path.push(cell);
        if cell == size * size - 1 {
            return true;
        }
        let mut dirs = [N, E, S, W];
        rng.shuffle(&mut dirs);
        for dir in dirs {
            if let Some(next) = neighbour(size, cell, dir) {
                if !seen[next] && walk(size, next, seen, path, rng) {
                    return true;
                }
            }
        }
        path.pop();
        false
    }
    let mut seen = vec![false; size * size];
    let mut path = Vec::new();
    walk(size, 0, &mut seen, &mut path, rng);
    path
}
