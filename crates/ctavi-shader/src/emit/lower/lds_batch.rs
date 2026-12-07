//! One meeting of the host waves for a run of LDS accesses only one half of the console wave
//! makes (`CTAVI_LDS_BATCH=1`, off).
//!
//! A console wave64 program run as two host waves of 32 keeps the console's order of LDS
//! accesses by a meeting of the two host waves before each access whose order counts
//! ([`super::LdsOrder`]): what the other half wrote before is seen, and what it reads later
//! is not yet overwritten. Two accesses need a meeting between them only if a lane of one half
//! makes the first and a lane of the other half the second (within one half, the host wave
//! runs them in order, as the console does). So where every lane that makes an access is in
//! one half, and the access before it in the same block (with no meeting since) was too, of
//! the same half, the meeting before it changes nothing and is left out: the other half
//! makes no LDS access from the meeting before the run to the meeting after it.
//!
//! Which lanes make an access: a lane runs it where its block's [`Structured::reach`] and
//! its guard hold. When that implies the lane's bit of a compare of its thread id `v0`
//! (as the program received it) with a constant `k` ([`Structured::masks`]), the lane is
//! thread `k`, which in a group whose first dimension is a multiple of 64 is console lane
//! `k % 64` of its wave: half `k % 64 / 32`. `CS_WriteRasterClassificationResults`
//! (`b8f3f7979d6bbc50`, 1,024 threads) has thread 0 clear 800 dwords of LDS in 400
//! `ds_write2_b32` before the group's first `s_barrier`: 400 meetings of console wave 0's two
//! host waves, one after the other, now one.

use std::collections::HashMap;

use crate::gfx10::{Fields, Operand};
use crate::ir::{EXEC, Program, Reg, Value};
use crate::structure::{Bool, Meets, Structured};

/// Whether runs of one-half LDS accesses share a meeting: only with `CTAVI_LDS_BATCH=1`.
/// Part of the translation: the shader cache keys on it.
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CTAVI_LDS_BATCH").is_some_and(|v| v == "1"))
}

#[cfg(test)]
thread_local! {
    /// A test's choice for [`on`], for its thread only.
    pub(crate) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// What the last [`one_half`] on this thread found: (offset of the access, half).
    pub(crate) static LAST: std::cell::RefCell<Vec<(usize, u8)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Returns `(mask_value, half)` when `inst` compares `v0` (thread X) with a small constant so
/// that every passing lane lies in one 32-lane half of its console wave (`0`: `0..31`, `1`: `32..63`).
fn compare_half(inst: &crate::ir::Inst, v0: Value, threads_x: u32) -> Option<(Value, u8)> {
    let Fields::Valu(v) = &inst.fields else {
        return None;
    };
    let (is_cmpx, rest) = match inst.name().strip_prefix("v_cmpx_") {
        Some(r) => (true, r),
        None => (false, inst.name().strip_prefix("v_cmp_")?),
    };
    let (op, signed) = match rest.strip_suffix("_u32") {
        Some(op) => (op, false),
        None => (rest.strip_suffix("_i32")?, true),
    };
    if v.dpp.is_some() || v.sdwa.is_some() || v.neg != 0 || v.abs != 0 {
        return None;
    }
    if signed && threads_x > i32::MAX as u32 {
        return None;
    }
    let constant = |operand: &Operand| match *operand {
        Operand::Const(c) => crate::resource::inline(c),
        Operand::Literal(x) => Some(x),
        _ => None,
    };
    let thread = |operand: &Operand| matches!(*operand, Operand::Vector { reg: 0, .. }) && inst.read(Reg::V(0)) == Some(v0);
    let (cmp, k) = match v.src.as_slice() {
        [a, b, ..] if thread(b) => match (constant(a), op) {
            (Some(k), "gt") => ("lt", k),
            (Some(k), "lt") => ("gt", k),
            (Some(k), "ge") => ("le", k),
            (Some(k), "le") => ("ge", k),
            (Some(k), "eq") => ("eq", k),
            _ => return None,
        },
        [a, b, ..] if thread(a) => (op, constant(b)?),
        _ => return None,
    };
    let half = match cmp {
        "eq" if !signed || k <= i32::MAX as u32 => (k % 64 / 32) as u8,
        // `v0` is unsigned `0..threads_x`; `0..31` is always half 0 of wave 0 regardless of X width.
        "lt" if k <= 32 => 0,
        "le" if k <= 31 => 0,
        // Above 31 belongs exclusively to half 1 (`32..63`) only when wave 0 is the only X wave.
        "gt" if threads_x == 64 && (31..64).contains(&k) => 1,
        "ge" if threads_x == 64 && (32..64).contains(&k) => 1,
        _ => return None,
    };
    let low = if is_cmpx {
        inst.write(Reg::S(EXEC))?
    } else {
        let Some(Operand::Scalar { code, .. }) = v.dst else {
            return None;
        };
        inst.write(Reg::S(code))?
    };
    Some((low, half))
}

/// The LDS accesses (block, instruction) that only lanes of one half of the console wave make,
/// with that half (0: lanes 0..31, 1: lanes 32..63). Empty unless [`on`] and a console wave64
/// compute program with groups of `threads` whose first dimension is a multiple of 64.
pub(super) fn one_half(p: &Program, st: &Structured, threads: [u32; 3]) -> HashMap<(usize, usize), u8> {
    let mut out = HashMap::new();
    if !on() || !p.wave64 || !threads[0].is_multiple_of(64) {
        return out;
    }
    let Some(&(_, v0)) = p.inputs.iter().find(|(r, _)| *r == Reg::V(0)) else {
        return out;
    };
    let tests: Vec<(Bool, u8)> = p
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter_map(|inst| {
            let (low, half) = compare_half(inst, v0, threads[0])?;
            let &bit = st.masks.get(&low)?;
            Some((bit, half))
        })
        .collect();
    if tests.is_empty() {
        return out;
    }
    let mut meets = Meets::default();
    for (b, block) in p.blocks.iter().enumerate() {
        for (i, inst) in block.insts.iter().enumerate() {
            let name = inst.name();
            if !matches!(inst.fields, Fields::Ds { gds: false, .. }) || name.starts_with("ds_swizzle") || name.contains("permute") {
                continue;
            }
            let mut runs = vec![(st.reach[b], true)];
            if let Some(g) = st.guards.get(b).and_then(|g| g.get(i)).copied().flatten() {
                runs.push((g, true));
            }
            for &(bit, half) in &tests {
                let mut not = runs.clone();
                not.push((bit, false));
                // (no lane runs it without being thread k)
                if !st.bools.meet_seen(&not, &mut meets) {
                    out.insert((b, i), half);
                    break;
                }
            }
        }
    }
    #[cfg(test)]
    LAST.set(out.iter().map(|(&(b, i), &h)| (p.blocks[b].insts[i].machine.offset, h)).collect());
    out
}
