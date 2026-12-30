use std::collections::{BTreeMap, BTreeSet};

use kvm_bindings::kvm_regs;

use kinship_twin::callfile::{CallFile, CallHeader, write_call_file};
use kinship_twin::compare::{self, Returns};
use kinship_twin::pages::{PAGE_SIZE, Page, Put, Source, Tape};
use kinship_twin::state::{FPU_LEN, REGS_LEN, SREGS_LEN, State, Vector};
use kinship_twin::walk;

fn put_u64(page: &mut Page, index: usize, value: u64) {
    page[index * 8..index * 8 + 8].copy_from_slice(&value.to_le_bytes());
}

fn empty_page() -> Page {
    Box::new([0u8; PAGE_SIZE])
}

#[test]
fn walk_4_level_maps_4k_2m_and_1g_pages() {
    let mut mem: BTreeMap<u64, Page> = BTreeMap::new();

    // PML4 at pfn 1: entry 0 -> PDPT at pfn 2, entry 256 (kernel half) -> ignored
    let mut pml4 = empty_page();
    put_u64(&mut pml4, 0, (2 << 12) | 1);
    put_u64(&mut pml4, 256, (9 << 12) | 1);
    mem.insert(1, pml4);

    // PDPT at pfn 2:
    //   entry 0 -> PD at pfn 3
    //   entry 1 -> 1 GiB page at pfn 0x4_0000 (1 GiB)
    let mut pdpt = empty_page();
    put_u64(&mut pdpt, 0, (3 << 12) | 1);
    put_u64(&mut pdpt, 1, (0x4_0000 << 12) | (1 << 7) | 1);
    mem.insert(2, pdpt);

    // PD at pfn 3:
    //   entry 0 -> PT at pfn 4
    //   entry 1 -> 2 MiB page at pfn 0x200 (2 MiB)
    let mut pd = empty_page();
    put_u64(&mut pd, 0, (4 << 12) | 1);
    put_u64(&mut pd, 1, (0x200 << 12) | (1 << 7) | 1);
    mem.insert(3, pd);

    // PT at pfn 4: entry 5 -> 4 KiB page at pfn 100
    let mut pt = empty_page();
    put_u64(&mut pt, 5, (100 << 12) | 1);
    mem.insert(4, pt);

    let mut found = Vec::new();
    walk::walk(|pfn| mem.get(&pfn).cloned(), 1 << 12, 0, |va, pfn, size| {
        found.push((va, pfn, size));
    });

    assert_eq!(
        found,
        vec![
            (5 * 4096, 100, 4096),
            (1 << 21, 0x200, 1 << 21),
            (1 << 30, 0x4_0000, 1 << 30),
        ]
    );
}

#[test]
fn walk_5_level_la57_maps_4k_page() {
    let mut mem: BTreeMap<u64, Page> = BTreeMap::new();

    // PML5 at pfn 10 -> PML4 at pfn 11
    let mut pml5 = empty_page();
    put_u64(&mut pml5, 0, (11 << 12) | 1);
    put_u64(&mut pml5, 256, (99 << 12) | 1); // upper half ignored
    mem.insert(10, pml5);

    let mut pml4 = empty_page();
    put_u64(&mut pml4, 0, (12 << 12) | 1);
    mem.insert(11, pml4);

    let mut pdpt = empty_page();
    put_u64(&mut pdpt, 0, (13 << 12) | 1);
    mem.insert(12, pdpt);

    let mut pd = empty_page();
    put_u64(&mut pd, 0, (14 << 12) | 1);
    mem.insert(13, pd);

    let mut pt = empty_page();
    put_u64(&mut pt, 3, (42 << 12) | 1);
    mem.insert(14, pt);

    let cr4_la57 = 1u64 << 12;
    let mut found = Vec::new();
    walk::walk(|pfn| mem.get(&pfn).cloned(), 10 << 12, cr4_la57, |va, pfn, size| {
        found.push((va, pfn, size));
    });

    assert_eq!(found, vec![(3 * 4096, 42, 4096)]);
}

#[test]
fn compare_ignores_put_bytes_and_dead_stack() {
    let mut base: BTreeMap<u64, Page> = BTreeMap::new();
    let mut pml4 = empty_page();
    put_u64(&mut pml4, 0, (2 << 12) | 1);
    base.insert(1, pml4);
    let mut pdpt = empty_page();
    put_u64(&mut pdpt, 0, (3 << 12) | 1);
    base.insert(2, pdpt);
    let mut pd = empty_page();
    put_u64(&mut pd, 0, (4 << 12) | 1);
    base.insert(3, pd);
    let mut pt = empty_page();
    put_u64(&mut pt, 16, (10 << 12) | 1); // va = 0x10000 (code/put page)
    put_u64(&mut pt, 17, (11 << 12) | 1); // va = 0x11000 (dead stack below rsp=0x12000)
    base.insert(4, pt);

    let old_page10 = empty_page();
    let mut new_page10 = empty_page();
    new_page10[0x10..0x15].copy_from_slice(&[0xe9, 1, 2, 3, 4]);

    let old_page11 = empty_page();
    let mut new_page11 = empty_page();
    new_page11[0x500] = 0xaa; // below rsp (0x12000)

    let mut old_mem = base.clone();
    old_mem.insert(10, old_page10);
    old_mem.insert(11, old_page11);

    let mut new_mem = base.clone();
    new_mem.insert(10, new_page10);
    new_mem.insert(11, new_page11);

    let touched: BTreeSet<u64> = [10, 11].into_iter().collect();
    let regs = kvm_regs {
        rsp: 0x12000,
        rax: 99,
        ..Default::default()
    };
    let puts = vec![Put {
        page: 10,
        offset: 0x10,
        bytes: vec![0xe9, 1, 2, 3, 4],
    }];

    let diff = compare::compare(
        1 << 12,
        0,
        &regs,
        (0x37f, 0x1f80),
        &regs,
        (0x37f, 0x1f80),
        Returns::Integer,
        &touched,
        &touched,
        |pfn| old_mem.get(&pfn).cloned(),
        |pfn| new_mem.get(&pfn).cloned(),
        |pfn| old_mem.get(&pfn).cloned(),
        &puts,
    );

    assert!(diff.is_same(), "expected same, got {diff:?}");
    assert_eq!(diff.dead_stack_bytes, 1);
}

struct MemSource(BTreeMap<u64, Page>);

impl Source for MemSource {
    fn page(&mut self, number: u64) -> anyhow::Result<Option<Page>> {
        Ok(self.0.get(&number).cloned())
    }
}

#[test]
fn callfile_round_trip() {
    let mut pages = BTreeMap::new();
    let mut p0 = empty_page();
    p0[0] = 0x42;
    pages.insert(1, p0);

    let mut src = MemSource(pages);
    let mut tape = Tape::new(&mut src);
    assert!(tape.page(1).unwrap().is_some());

    let state = State {
        regs: vec![0u8; REGS_LEN],
        sregs: vec![0u8; SREGS_LEN],
        vector: Vector::Fpu(vec![0u8; FPU_LEN]),
        xcrs: Vec::new(),
        cpuid: Vec::new(),
        msrs: vec![(0xc000_0102, 0x1234)],
    };
    let header = CallHeader {
        state,
        memory: 64 * 1024 * 1024,
        function: "adler32_z".into(),
        build_id: "abc".into(),
        number: 7,
        args: vec![1, 2, 3],
    };

    let tmp = std::env::temp_dir().join(format!("kinship-callfile-test-{}.call", std::process::id()));
    write_call_file(&tmp, &header, &mut tape).unwrap();
    let mut loaded = CallFile::read(&tmp).unwrap();
    let _ = std::fs::remove_file(&tmp);

    assert_eq!(loaded.header.function, "adler32_z");
    assert_eq!(loaded.header.number, 7);
    assert_eq!(loaded.header.args, vec![1, 2, 3]);
    assert_eq!(loaded.page_count(), 1);
    assert_eq!(loaded.page(1).unwrap().unwrap()[0], 0x42);
    assert!(loaded.page(99).unwrap().is_none());
}

#[test]
fn the_timing_loop_calls_and_finds_what_it_puts_back() {
    use kinship_twin::speed::{Kept, assemble};
    let (page, end) = assemble(0x1000, 0x5040, &[]).unwrap();
    assert_eq!((page.len(), end), (4096, 29));
    assert_eq!(page[15], 0xe8); // call rel32
    let far = i32::from_le_bytes(page[16..20].try_into().unwrap());
    assert_eq!(0x1000 + 20 + i64::from(far), 0x5040);
    assert_eq!(i32::from_le_bytes(page[25..29].try_into().unwrap()), -29);

    let kept = [Kept { address: 0x7000, bytes: (0..12).collect() }];
    let (page, _) = assemble(0x1000, 0x5040, &kept).unwrap();
    assert_eq!(page[..2], [0x48, 0xbf]);
    let first = 13 + 4 + i32::from_le_bytes(page[13..17].try_into().unwrap()) as usize;
    assert_eq!(page[first..], [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    // The last four bytes are read and written without the 64-bit prefix.
    assert_eq!(page[24..26], [0x8b, 0x05]);
    assert_eq!(page[30..36], [0x89, 0x87, 8, 0, 0, 0]);
    assert!(assemble(0x1000, 0x5040, &[Kept { address: 0, bytes: vec![0; 3000] }]).is_err());
}

#[test]
fn a_page_only_one_twin_mapped_counts_only_when_it_was_written() {
    let mut old_mem: BTreeMap<u64, Page> = BTreeMap::new();
    for (table, next) in [(1, 2), (2, 3), (3, 4)] {
        let mut page = empty_page();
        put_u64(&mut page, 0, (next << 12) | 1);
        old_mem.insert(table, page);
    }
    old_mem.insert(4, empty_page());
    let mut code = empty_page();
    code[7] = 0xc3;
    let before = BTreeMap::from([(10, code.clone())]);

    let mut new_mem = old_mem.clone();
    put_u64(new_mem.get_mut(&4).unwrap(), 16, (10 << 12) | 1);
    // The new version's own bytes are in that page. They must not count as a difference.
    let puts = vec![Put { page: 10, offset: 0x100, bytes: vec![1, 2, 3] }];
    code[0x100..0x103].copy_from_slice(&[1, 2, 3]);
    new_mem.insert(10, code.clone());

    let regs = kvm_regs { rsp: 0x9000, ..Default::default() };
    let control = (0x37f, 0x1f80);
    let differs = |new_mem: &BTreeMap<u64, Page>| {
        let diff = compare::compare(
            1 << 12,
            0,
            &regs,
            control,
            &regs,
            control,
            Returns::Integer,
            &BTreeSet::from([4]),
            &BTreeSet::from([4, 10]),
            |pfn| old_mem.get(&pfn).cloned(),
            |pfn| new_mem.get(&pfn).cloned(),
            |pfn| before.get(&pfn).cloned(),
            &puts,
        );
        !diff.is_same()
    };
    assert!(!differs(&new_mem));
    code[9] = 0x55;
    new_mem.insert(10, code);
    assert!(differs(&new_mem));
}
