//! The built `forge.exe` must be a GUI-subsystem program, so no console window opens.
//! `CARGO_BIN_EXE_forge` makes Cargo build the binary before this test runs.
#![cfg(windows)]
#![allow(clippy::expect_used)]

/// PE optional-header `Subsystem` value for `IMAGE_SUBSYSTEM_WINDOWS_GUI` (3 is a console program).
const WINDOWS_GUI: u16 = 2;

/// Read the `Subsystem` field out of a PE image.
fn pe_subsystem(bytes: &[u8]) -> u16 {
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let pe = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    assert_eq!(&bytes[pe..pe + 4], b"PE\0\0", "not a PE file");
    // The COFF header is 20 bytes after the 4-byte signature; Subsystem sits at offset 68 of the
    // optional header (the same for PE32 and PE32+).
    word(pe + 4 + 20 + 68)
}

#[test]
fn built_forge_exe_is_a_gui_subsystem_program() {
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_forge"));
    let bytes = std::fs::read(exe).expect("the built forge.exe must exist and be readable");
    assert_eq!(
        pe_subsystem(&bytes),
        WINDOWS_GUI,
        "{} is not a WINDOWS_GUI program",
        exe.display()
    );
}

/// The parser itself: a console-subsystem system binary must read as 3, not 2.
#[test]
fn pe_reader_tells_console_from_gui() {
    let system = std::env::var_os("SystemRoot").expect("SystemRoot is set on Windows");
    let cmd = std::path::Path::new(&system)
        .join("System32")
        .join("where.exe");
    let bytes = std::fs::read(&cmd).expect("read where.exe");
    assert_eq!(pe_subsystem(&bytes), 3, "where.exe is a console program");
}
