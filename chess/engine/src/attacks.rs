// Precomputed attack tables. Magic bitboards for sliding pieces, generated once at
// startup by brute-force magic search (deterministic, seeded PRNG).
use std::sync::OnceLock;

pub const WHITE: usize = 0;
pub const BLACK: usize = 1;

#[derive(Clone, Copy)]
pub struct Magic {
    pub mask: u64,
    pub magic: u64,
    pub shift: u32,
    pub offset: usize,
}

pub struct Tables {
    pub knight: [u64; 64],
    pub king: [u64; 64],
    pub pawn: [[u64; 64]; 2],
    pub rook: [Magic; 64],
    pub bishop: [Magic; 64],
    pub rook_atk: Vec<u64>,
    pub bishop_atk: Vec<u64>,
}

static TABLES: OnceLock<Tables> = OnceLock::new();

pub fn tables() -> &'static Tables {
    TABLES.get_or_init(Tables::new)
}

#[inline]
pub fn file_of(sq: usize) -> i32 {
    (sq & 7) as i32
}
#[inline]
pub fn rank_of(sq: usize) -> i32 {
    (sq >> 3) as i32
}
#[inline]
pub fn make_sq(file: i32, rank: i32) -> usize {
    (rank * 8 + file) as usize
}

const ROOK_DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const BISHOP_DIRS: [(i32, i32); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];

fn slide(sq: usize, occ: u64, dirs: &[(i32, i32)]) -> u64 {
    let mut out = 0u64;
    let (f0, r0) = (file_of(sq), rank_of(sq));
    for &(df, dr) in dirs {
        let (mut f, mut r) = (f0 + df, r0 + dr);
        while (0..8).contains(&f) && (0..8).contains(&r) {
            let t = make_sq(f, r);
            out |= 1u64 << t;
            if occ & (1u64 << t) != 0 {
                break;
            }
            f += df;
            r += dr;
        }
    }
    out
}

fn rook_attacks_slow(sq: usize, occ: u64) -> u64 {
    slide(sq, occ, &ROOK_DIRS)
}
fn bishop_attacks_slow(sq: usize, occ: u64) -> u64 {
    slide(sq, occ, &BISHOP_DIRS)
}

fn rook_mask(sq: usize) -> u64 {
    let mut m = 0u64;
    let (f0, r0) = (file_of(sq), rank_of(sq));
    for &(df, dr) in &ROOK_DIRS {
        let (mut f, mut r) = (f0 + df, r0 + dr);
        while (0..8).contains(&(f + df)) && (0..8).contains(&(r + dr)) {
            // exclude the outer edge: it never changes the attack set
            m |= 1u64 << make_sq(f, r);
            f += df;
            r += dr;
        }
    }
    m
}

fn bishop_mask(sq: usize) -> u64 {
    let mut m = 0u64;
    let (f0, r0) = (file_of(sq), rank_of(sq));
    for &(df, dr) in &BISHOP_DIRS {
        let (mut f, mut r) = (f0 + df, r0 + dr);
        while (0..8).contains(&(f + df)) && (0..8).contains(&(r + dr)) {
            m |= 1u64 << make_sq(f, r);
            f += df;
            r += dr;
        }
    }
    m
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn sparse(&mut self) -> u64 {
        self.next() & self.next() & self.next()
    }
}

// Enumerate all subsets of `mask` as occupancies.
fn subsets(mask: u64, mut f: impl FnMut(u64, usize)) {
    let mut sub = 0u64;
    let mut idx = 0usize;
    loop {
        f(sub, idx);
        sub = sub.wrapping_sub(mask) & mask;
        if sub == 0 {
            break;
        }
        idx += 1;
    }
}

fn init_magics<F>(
    slow: F,
    masks: [u64; 64],
    rng: &mut Rng,
    table: &mut Vec<u64>,
) -> [Magic; 64]
where
    F: Fn(usize, u64) -> u64,
{
    let mut magics = [0u64; 64];
    let mut shifts = [0u32; 64];
    let mut offsets = [0usize; 64];
    let mut sizes = [0usize; 64];

    // First work out table sizes and offsets.
    let mut total = 0usize;
    for sq in 0..64 {
        let bits = masks[sq].count_ones();
        shifts[sq] = 64 - bits;
        offsets[sq] = total;
        sizes[sq] = 1usize << bits;
        total += sizes[sq];
    }
    table.clear();
    table.resize(total, 0);

    let mut occupancy = vec![0u64; 4096];
    let mut reference = vec![0u64; 4096];
    let mut used_epoch = vec![0u32; 4096];
    let mut epoch = 0u32;

    for sq in 0..64 {
        let mask = masks[sq];
        let bits = mask.count_ones();
        let n = 1usize << bits;

        let mut cnt = 0usize;
        subsets(mask, |occ, i| {
            occupancy[i] = occ;
            reference[i] = slow(sq, occ);
            cnt += 1;
        });
        debug_assert_eq!(cnt, n);

        let mut found = false;
        for attempt in 0.. {
            let candidate = rng.sparse();
            // Prune obviously bad magics cheaply.
            if ((mask.wrapping_mul(candidate)) >> 56).count_ones() < 6 && attempt < 1_000_000 {
                // not a hard requirement, just makes searching faster
            }
            epoch += 1;
            let mut ok = true;
            for i in 0..n {
                let idx = ((occupancy[i].wrapping_mul(candidate)) >> shifts[sq]) as usize;
                let slot = offsets[sq] + idx;
                if used_epoch[idx] == epoch && table[slot] != reference[i] {
                    ok = false;
                    break;
                }
                if used_epoch[idx] != epoch {
                    used_epoch[idx] = epoch;
                    table[slot] = reference[i];
                }
            }
            if ok {
                magics[sq] = candidate;
                found = true;
                break;
            }
            if attempt > 100_000_000 {
                break;
            }
        }
        assert!(found, "magic not found for square {sq}");
    }

    let mut out = [Magic {
        mask: 0,
        magic: 0,
        shift: 0,
        offset: 0,
    }; 64];
    for sq in 0..64 {
        out[sq] = Magic {
            mask: masks[sq],
            magic: magics[sq],
            shift: shifts[sq],
            offset: offsets[sq],
        };
    }
    out
}

impl Tables {
    fn new() -> Tables {
        let mut knight = [0u64; 64];
        let mut king = [0u64; 64];
        let mut pawn = [[0u64; 64]; 2];

        let knight_d = [
            (1, 2),
            (2, 1),
            (2, -1),
            (1, -2),
            (-1, -2),
            (-2, -1),
            (-2, 1),
            (-1, 2),
        ];
        let king_d = [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ];

        for sq in 0..64 {
            let (f0, r0) = (file_of(sq), rank_of(sq));
            for &(df, dr) in &knight_d {
                let (f, r) = (f0 + df, r0 + dr);
                if (0..8).contains(&f) && (0..8).contains(&r) {
                    knight[sq] |= 1u64 << make_sq(f, r);
                }
            }
            for &(df, dr) in &king_d {
                let (f, r) = (f0 + df, r0 + dr);
                if (0..8).contains(&f) && (0..8).contains(&r) {
                    king[sq] |= 1u64 << make_sq(f, r);
                }
            }
            // white pawn attacks (upward)
            for df in [-1i32, 1] {
                let (f, r) = (f0 + df, r0 + 1);
                if (0..8).contains(&f) && (0..8).contains(&r) {
                    pawn[WHITE][sq] |= 1u64 << make_sq(f, r);
                }
                let (f, r) = (f0 + df, r0 - 1);
                if (0..8).contains(&f) && (0..8).contains(&r) {
                    pawn[BLACK][sq] |= 1u64 << make_sq(f, r);
                }
            }
        }

        let mut rook_masks = [0u64; 64];
        let mut bishop_masks = [0u64; 64];
        for sq in 0..64 {
            rook_masks[sq] = rook_mask(sq);
            bishop_masks[sq] = bishop_mask(sq);
        }

        let mut rng = Rng(0x9E3779B97F4A7C15);
        let mut rook_atk: Vec<u64> = Vec::new();
        let rook = init_magics(
            rook_attacks_slow,
            rook_masks,
            &mut rng,
            &mut rook_atk,
        );
        let mut bishop_atk: Vec<u64> = Vec::new();
        let bishop = init_magics(
            bishop_attacks_slow,
            bishop_masks,
            &mut rng,
            &mut bishop_atk,
        );

        Tables {
            knight,
            king,
            pawn,
            rook,
            bishop,
            rook_atk,
            bishop_atk,
        }
    }
}

#[inline]
pub fn rook_attacks(sq: usize, occ: u64) -> u64 {
    let t = tables();
    let m = &t.rook[sq];
    let idx = ((occ & m.mask).wrapping_mul(m.magic) >> m.shift) as usize;
    t.rook_atk[m.offset + idx]
}

#[inline]
pub fn bishop_attacks(sq: usize, occ: u64) -> u64 {
    let t = tables();
    let m = &t.bishop[sq];
    let idx = ((occ & m.mask).wrapping_mul(m.magic) >> m.shift) as usize;
    t.bishop_atk[m.offset + idx]
}

#[inline]
pub fn queen_attacks(sq: usize, occ: u64) -> u64 {
    rook_attacks(sq, occ) | bishop_attacks(sq, occ)
}
