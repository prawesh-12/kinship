//! Comparing two completed twin runs across architectural registers and user-space memory.

use std::collections::BTreeSet;

use kvm_bindings::kvm_regs;

use crate::pages::{PAGE_SIZE, Page, Put};
use crate::walk;

const DIRECTION_FLAG: u64 = 1 << 10;
const MXCSR_CONTROL_MASK: u32 = 0xffc0;
const DEAD_STACK_WINDOW: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Returns {
    Integer,
    Integer32,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub register: Option<String>,
    pub bytes: u64,
    pub first: Option<u64>,
    pub dead_stack_bytes: u64,
    pub kernel_pages: u64,
    pub pages_compared: u64,
}

impl Diff {
    pub fn is_same(&self) -> bool {
        self.register.is_none() && self.bytes == 0
    }
}

pub fn compare_regs(
    old: &kvm_regs,
    old_ctl: (u16, u32),
    new: &kvm_regs,
    new_ctl: (u16, u32),
    returns: Returns,
) -> Option<String> {
    match returns {
        Returns::Integer if old.rax != new.rax => return Some("rax".into()),
        Returns::Integer32 if (old.rax as u32) != (new.rax as u32) => return Some("eax".into()),
        _ => {}
    }

    let checks: &[(&str, u64, u64)] = &[
        ("rbx", old.rbx, new.rbx),
        ("rbp", old.rbp, new.rbp),
        ("rsp", old.rsp, new.rsp),
        ("r12", old.r12, new.r12),
        ("r13", old.r13, new.r13),
        ("r14", old.r14, new.r14),
        ("r15", old.r15, new.r15),
    ];
    for &(name, a, b) in checks {
        if a != b {
            return Some(name.into());
        }
    }
    if (old.rflags ^ new.rflags) & DIRECTION_FLAG != 0 {
        return Some("df".into());
    }
    if old_ctl.0 != new_ctl.0 {
        return Some("fcw".into());
    }
    if (old_ctl.1 & MXCSR_CONTROL_MASK) != (new_ctl.1 & MXCSR_CONTROL_MASK) {
        return Some("mxcsr".into());
    }
    None
}

/// Build a byte mask for a physical page marking bytes intentionally modified by `puts`.
fn put_mask(pfn: u64, puts: &[Put]) -> [bool; PAGE_SIZE] {
    let mut mask = [false; PAGE_SIZE];
    for put in puts {
        if put.page == pfn {
            let end = (put.offset + put.bytes.len()).min(PAGE_SIZE);
            for slot in &mut mask[put.offset..end] {
                *slot = true;
            }
        }
    }
    mask
}

/// Compares the registers and user-space memory of two twins. `before` returns a page as it was before the call.
///
/// An address that only one twin has mapped is a difference only if its page was written. The guest kernel maps a file
/// page and its neighbours when code or data there is first used, so such mappings can differ.
#[allow(clippy::too_many_arguments)]
pub fn compare(
    cr3: u64,
    cr4: u64,
    old_regs: &kvm_regs,
    old_ctl: (u16, u32),
    new_regs: &kvm_regs,
    new_ctl: (u16, u32),
    returns: Returns,
    old_touched: &BTreeSet<u64>,
    new_touched: &BTreeSet<u64>,
    mut read_old: impl FnMut(u64) -> Option<Page>,
    mut read_new: impl FnMut(u64) -> Option<Page>,
    mut before: impl FnMut(u64) -> Option<Page>,
    ignore_puts: &[Put],
) -> Diff {
    let register = compare_regs(old_regs, old_ctl, new_regs, new_ctl, returns);
    let mut diff = Diff {
        register,
        bytes: 0,
        first: None,
        dead_stack_bytes: 0,
        kernel_pages: 0,
        pages_compared: 0,
    };

    let mut visited_va = BTreeSet::new();
    let mut old_map = std::collections::BTreeMap::new();
    let mut new_map = std::collections::BTreeMap::new();

    walk::walk(&mut read_old, cr3, cr4, |va, pfn, size| {
        let count = size / PAGE_SIZE as u64;
        for i in 0..count {
            let page_va = va + i * PAGE_SIZE as u64;
            let page_pfn = pfn + i;
            if old_touched.contains(&page_pfn) || new_touched.contains(&page_pfn) {
                visited_va.insert(page_va);
            }
            old_map.insert(page_va, page_pfn);
        }
    });

    walk::walk(&mut read_new, cr3, cr4, |va, pfn, size| {
        let count = size / PAGE_SIZE as u64;
        for i in 0..count {
            let page_va = va + i * PAGE_SIZE as u64;
            let page_pfn = pfn + i;
            if old_map.get(&page_va) != Some(&page_pfn)
                || old_touched.contains(&page_pfn)
                || new_touched.contains(&page_pfn)
            {
                visited_va.insert(page_va);
            }
            new_map.insert(page_va, page_pfn);
        }
    });

    // Also inspect pages mapped only in old.
    for &page_va in old_map.keys() {
        if !new_map.contains_key(&page_va) {
            visited_va.insert(page_va);
        }
    }

    let zero = Box::new([0u8; PAGE_SIZE]);
    for va in visited_va {
        let old_pfn = old_map.get(&va).copied();
        let new_pfn = new_map.get(&va).copied();
        if old_pfn == new_pfn
            && old_pfn.is_some_and(|p| !old_touched.contains(&p) && !new_touched.contains(&p))
        {
            continue;
        }

        // A page that a twin never touched has not changed.
        let old_page = old_pfn.and_then(|pfn| read_old(pfn).or_else(|| before(pfn)));
        let new_page = new_pfn.and_then(|pfn| read_new(pfn).or_else(|| before(pfn)));
        let p = old_page.as_deref().unwrap_or(&zero);
        let q = new_page.as_deref().unwrap_or(&zero);

        diff.pages_compared += 1;
        if p == q {
            continue;
        }

        let old_mask = old_pfn.map(|pfn| put_mask(pfn, ignore_puts));
        let new_mask = new_pfn.map(|pfn| put_mask(pfn, ignore_puts));

        if let (Some(pfn), None) | (None, Some(pfn)) = (old_pfn, new_pfn) {
            let (now, mask) = if old_pfn.is_some() { (p, old_mask) } else { (q, new_mask) };
            let unwritten = before(pfn).is_some_and(|was| {
                (0..PAGE_SIZE).all(|i| now[i] == was[i] || mask.is_some_and(|mask| mask[i]))
            });
            if unwritten {
                continue;
            }
        }

        for i in 0..PAGE_SIZE {
            if p[i] == q[i] {
                continue;
            }
            if old_mask.is_some_and(|m| m[i]) || new_mask.is_some_and(|m| m[i]) {
                continue;
            }
            let addr = va + i as u64;
            if addr < old_regs.rsp && addr >= old_regs.rsp.saturating_sub(DEAD_STACK_WINDOW) {
                diff.dead_stack_bytes += 1;
            } else {
                if diff.bytes == 0 {
                    diff.first = Some(addr);
                }
                diff.bytes += 1;
            }
        }
    }

    // Count kernel/physical touched pages that differ (informational only).
    let touched_all: BTreeSet<u64> = old_touched.union(new_touched).copied().collect();
    for pfn in touched_all {
        let p = read_old(pfn);
        let q = read_new(pfn);
        if p != q {
            diff.kernel_pages += 1;
        }
    }

    diff
}
