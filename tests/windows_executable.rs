//! What the linker writes into the Windows executable.
#![cfg(windows)]

/// The main thread draws the elements of plugins inside one another. Windows
/// gives a program's first thread 1 MB of stack unless its executable asks
/// for more, and 18 boxes in one another used that up; Linux and macOS give
/// it 8 MB.
#[test]
fn the_main_thread_has_the_stack_other_systems_give_it() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_tidalfast")).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(exe[at..at + 4].try_into().unwrap());
    let pe = u32_at(0x3c) as usize;
    assert_eq!(&exe[pe..pe + 4], b"PE\0\0");
    let header = pe + 24;
    assert_eq!(exe[header..header + 2], [0x0b, 0x02], "a 64-bit executable");
    let stack = u64::from_le_bytes(exe[header + 72..header + 80].try_into().unwrap());
    assert!(stack >= 8 * 1024 * 1024, "{stack}");
}
