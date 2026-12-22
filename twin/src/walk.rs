//! x86-64 page-table walker supporting both 4-level and 5-level (LA57) paging.

use crate::pages::Page;

const PRESENT: u64 = 1;
const LARGE_PAGE: u64 = 1 << 7;
const CR4_LA57: u64 = 1 << 12;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

/// Walk the lower (user-space) half of the page tables rooted at `cr3`.
///
/// Calls `each(virtual_addr, physical_page_number, page_size_bytes)` for every mapped leaf.
/// Handles 4 KiB, 2 MiB, and 1 GiB pages, and both 4-level and 5-level (LA57) tables.
pub fn walk(
    mut read: impl FnMut(u64) -> Option<Page>,
    cr3: u64,
    cr4: u64,
    mut each: impl FnMut(u64, u64, u64),
) {
    let root = (cr3 & ADDR_MASK) >> 12;
    let top_shift = if cr4 & CR4_LA57 != 0 { 48 } else { 39 };
    walk_level(&mut read, root, 0, top_shift, top_shift, 0..256, &mut each);
}

/// Walk ALL present page-table pages (both lower and upper halves) from `cr3`.
/// Used before saving a call file so speculative table walks can succeed on replay.
pub fn walk_tables(
    mut read: impl FnMut(u64) -> Option<Page>,
    cr3: u64,
    cr4: u64,
) {
    let root = (cr3 & ADDR_MASK) >> 12;
    let top_shift = if cr4 & CR4_LA57 != 0 { 48 } else { 39 };
    walk_table_pages(&mut read, root, top_shift);
}

fn read_entry(page: &Page, index: usize) -> u64 {
    let start = index * 8;
    u64::from_le_bytes(page[start..start + 8].try_into().unwrap_or([0; 8]))
}

fn walk_level(
    read: &mut impl FnMut(u64) -> Option<Page>,
    table_pfn: u64,
    base_va: u64,
    shift: u32,
    top_shift: u32,
    range: std::ops::Range<usize>,
    each: &mut impl FnMut(u64, u64, u64),
) {
    let Some(table) = read(table_pfn) else {
        return;
    };

    for idx in range {
        let entry = read_entry(&table, idx);
        if entry & PRESENT == 0 {
            continue;
        }
        let va = base_va | ((idx as u64) << shift);
        let paddr = entry & ADDR_MASK;

        if shift == 12 {
            each(va, paddr >> 12, 4096);
        } else if shift <= 30 && entry & LARGE_PAGE != 0 {
            let page_size = 1u64 << shift;
            let aligned_paddr = paddr & !(page_size - 1);
            each(va, aligned_paddr >> 12, page_size);
        } else {
            let next_shift = shift - 9;
            // Only the top level is restricted to the lower half (0..256).
            let _ = top_shift;
            walk_level(read, paddr >> 12, va, next_shift, top_shift, 0..512, each);
        }
    }
}

fn walk_table_pages(read: &mut impl FnMut(u64) -> Option<Page>, table_pfn: u64, shift: u32) {
    let Some(table) = read(table_pfn) else {
        return;
    };
    if shift == 12 {
        return;
    }
    for idx in 0..512 {
        let entry = read_entry(&table, idx);
        if entry & PRESENT == 0 {
            continue;
        }
        if shift <= 30 && entry & LARGE_PAGE != 0 {
            continue;
        }
        let next_pfn = (entry & ADDR_MASK) >> 12;
        walk_table_pages(read, next_pfn, shift - 9);
    }
}

/// Translate a single virtual address to its physical page number using `read`.
pub fn translate(mut read: impl FnMut(u64) -> Option<Page>, cr3: u64, cr4: u64, va: u64) -> Option<u64> {
    let mut pfn = (cr3 & ADDR_MASK) >> 12;
    let top_shift = if cr4 & CR4_LA57 != 0 { 48 } else { 39 };
    let mut shift = top_shift;

    loop {
        let table = read(pfn)?;
        let idx = ((va >> shift) & 0x1ff) as usize;
        let entry = read_entry(&table, idx);
        if entry & PRESENT == 0 {
            return None;
        }
        let paddr = entry & ADDR_MASK;
        if shift == 12 || (shift <= 30 && entry & LARGE_PAGE != 0) {
            let mask = (1u64 << shift) - 1;
            return Some(((paddr & !mask) | (va & mask)) >> 12);
        }
        pfn = paddr >> 12;
        shift -= 9;
    }
}
