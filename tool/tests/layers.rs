//! Integration test for shared layer building (requires root and loaded `virtax_host`).

use kinship::layers;
use kinship_plan::record::PageEdit;
use virtax_host_module::{Control, PAGE};
use virtax_machine::Bytes;

#[test]
#[ignore = "needs root and the host module loaded"]
fn build_and_view_stacked_layers() {
    let control = Control::open().expect("open virtax_host control");
    let size = 4 * PAGE;
    let base_name = format!("kin-test-base-{}", std::process::id());
    let l1_name = format!("kin-test-l1-{}", std::process::id());
    let l2_name = format!("kin-test-l2-{}", std::process::id());

    let region = control
        .create(Bytes(size), &[], &layers::layer_name(&base_name).unwrap())
        .unwrap()
        .unwrap();
    control
        .freeze(&region.name, &layers::layer_name(&format!("{base_name}.top")).unwrap())
        .unwrap()
        .unwrap();
    control.remove(&region.name).unwrap().unwrap();

    let e1 = PageEdit {
        layer: l1_name.clone(),
        page: 0,
        offset: 16,
        old: vec![0, 0, 0, 0],
        new: vec![1, 2, 3, 4],
    };
    layers::build(&control, size, std::slice::from_ref(&base_name), &l1_name, &[&e1]).unwrap();

    let e2 = PageEdit {
        layer: l2_name.clone(),
        page: 1,
        offset: 32,
        old: vec![0, 0],
        new: vec![9, 8],
    };
    layers::build(
        &control,
        size,
        &[base_name.clone(), l1_name.clone()],
        &l2_name,
        &[&e2],
    )
    .unwrap();

    let base_pages = layers::view(&control, size, std::slice::from_ref(&base_name), &[0, 1]).unwrap();
    assert_eq!(&base_pages[0][16..20], &[0, 0, 0, 0]);
    assert_eq!(&base_pages[1][32..34], &[0, 0]);

    let top_pages = layers::view(
        &control,
        size,
        &[base_name.clone(), l1_name.clone(), l2_name.clone()],
        &[0, 1],
    )
    .unwrap();
    assert_eq!(&top_pages[0][16..20], &[1, 2, 3, 4]);
    assert_eq!(&top_pages[1][32..34], &[9, 8]);

    let bad = PageEdit {
        layer: "kin-test-bad".into(),
        page: 0,
        offset: 16,
        old: vec![99, 99, 99, 99],
        new: vec![7, 7, 7, 7],
    };
    assert!(layers::build(&control, size, std::slice::from_ref(&base_name), "kin-test-bad", &[&bad]).is_err());

    let _ = control.forget(&layers::layer_name(&l2_name).unwrap());
    let _ = control.forget(&layers::layer_name(&l1_name).unwrap());
    let _ = control.forget(&layers::layer_name(&base_name).unwrap());
}
