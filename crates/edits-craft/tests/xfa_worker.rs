//! XFA forms are converted in a process of their own (M25): a hostile
//! template can't take this process's memory or time. This test binary
//! serves as its own worker, as the app does, so it runs without the test
//! harness.

use edits_craft::xfa::samples;

fn main() {
    if edits_craft::xfa_worker::serve_if_requested() {
        return;
    }
    converts_in_a_worker();
    damaged_form_fails_cleanly();
    println!("xfa_worker: 2 passed");
}

fn dir() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("edits-xfa-worker-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn own_memory() -> u64 {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new().unwrap();
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
    sys.process(pid).map(|p| if cfg!(windows) { p.virtual_memory() } else { p.memory() }).unwrap_or(0)
}

fn converts_in_a_worker() {
    let d = dir();
    let src = d.join("form.pdf");
    std::fs::write(&src, samples::shell(&samples::fields_xdp())).unwrap();
    let out = d.join("copy.pdf");
    let before = own_memory();
    let r = edits_craft::xfa_worker::convert(&src, "", &out).unwrap().expect("a dynamic form");
    let grew = own_memory().saturating_sub(before);
    assert!(r.pages >= 1 && r.fields >= 3, "{r:?}");
    assert!(out.exists());
    assert!(grew < 50_000_000, "this process grew by {grew} bytes");
    let blank = d.join("blank.pdf");
    std::fs::write(&blank, edits_edit::blank_pdf(595.0, 842.0, 1, None)).unwrap();
    assert!(edits_craft::xfa_worker::convert(&blank, "", &d.join("b.pdf")).unwrap().is_none());
    println!("converted in a worker: {r:?}, this process grew {} MB", grew / 1_000_000);
}

fn damaged_form_fails_cleanly() {
    let d = dir();
    let src = d.join("bad.pdf");
    let x = samples::fields_xdp();
    std::fs::write(&src, samples::shell(&x[..x.len() / 2])).unwrap();
    let out = d.join("bad-copy.pdf");
    let e = edits_craft::xfa_worker::convert(&src, "", &out).unwrap_err();
    assert!(e.starts_with("the form could not be laid out"), "{e}");
    assert!(!out.exists());
    println!("damaged: {e}");
}
