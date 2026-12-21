//! Form scripts in their own process (M24): a script that eats memory or
//! never ends is stopped without harm to this process, and the next script
//! still runs. This test binary serves as its own script worker, as the app
//! does, so it runs without the test harness.

use std::time::{Duration, Instant};

use edits_craft::script::Scripts;
use edits_edit::Session;
use edits_edit::forms::FieldValue;
use edits_edit::pdf::Ref;

fn main() {
    if edits_craft::script_worker::serve_if_requested() {
        return;
    }
    huge_string_is_stopped();
    endless_script_does_not_block_the_next();
    println!("script_worker: 2 passed");
}

fn session(bytes: Vec<u8>, tag: &str) -> Session {
    let dir = std::env::temp_dir().join(format!("edits-js-worker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{tag}.pdf"));
    std::fs::write(&p, bytes).unwrap();
    Session::open(&p).unwrap()
}

fn id(s: &mut Session, name: &str) -> Ref {
    s.fields().unwrap().iter().find(|f| f.field.name == name).unwrap().field.obj
}

fn value(s: &mut Session, name: &str) -> String {
    let f = s.fields().unwrap().into_iter().find(|f| f.field.name == name).unwrap();
    match f.field.value {
        FieldValue::Text(t) => t,
        v => panic!("{v:?}"),
    }
}

fn own_memory() -> u64 {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new().unwrap();
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
    sys.process(pid).map(|p| if cfg!(windows) { p.virtual_memory() } else { p.memory() }).unwrap_or(0)
}

fn huge_string_is_stopped() {
    let calcs = [("huge", "var s = \"x\"; while (true) s += s; event.value = s;"), ("after", "event.value = \"ran\";")];
    let mut s = session(edits_edit::fixtures::calc_form_pdf(&calcs), "huge");
    let mut js = Scripts::new(&mut s, "huge.pdf").unwrap().unwrap();
    let before = own_memory();
    let t = Instant::now();
    let input = id(&mut s, "in");
    let c = js.commit(&mut s, input, FieldValue::Text("1".into())).unwrap();
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert_eq!(c.effects.errors.len(), 1, "{c:?}");
    assert!(c.effects.errors[0].contains("memory"), "{:?}", c.effects.errors);
    let grew = own_memory().saturating_sub(before);
    assert!(grew < 100_000_000, "this process grew by {grew} bytes");
    assert_eq!(value(&mut s, "after"), "ran", "the next script runs in a new worker");
    println!("huge: {:?}, this process grew {} MB: {:?}", t.elapsed(), grew / 1_000_000, c.effects.errors);
}

fn endless_script_does_not_block_the_next() {
    // A pattern that backtracks without end: no loop count stops it, only time.
    let calcs = [
        ("slow", "event.value = /^(a+)+$/.test(\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!\");"),
        ("after", "event.value = \"ran\";"),
    ];
    let mut s = session(edits_edit::fixtures::calc_form_pdf(&calcs), "loop");
    let mut js = Scripts::new(&mut s, "loop.pdf").unwrap().unwrap();
    let t = Instant::now();
    let input = id(&mut s, "in");
    let c = js.commit(&mut s, input, FieldValue::Text("1".into())).unwrap();
    assert!(t.elapsed() < Duration::from_millis(2500), "{:?}", t.elapsed());
    assert_eq!(c.effects.errors.len(), 1, "{c:?}");
    assert!(c.effects.errors[0].contains("time"), "{:?}", c.effects.errors);
    assert_eq!(value(&mut s, "after"), "ran", "{c:?}");
    // A script ended for its time does not run again in this document.
    let again = Instant::now();
    let c = js.commit(&mut s, input, FieldValue::Text("2".into())).unwrap();
    assert!(c.effects.errors.is_empty(), "reported once: {c:?}");
    assert!(again.elapsed() < Duration::from_millis(300), "{:?}", again.elapsed());
    assert_eq!(value(&mut s, "after"), "ran");
    println!("slow: {:?}", t.elapsed());
}
