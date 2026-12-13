//! Diagnostic: can Windows itself be made to refuse a second opener of a HID
//! device, with no filter driver involved — i.e. can an exclusive read take the
//! place of HidHide?
//!
//! The claim under test: the HID class driver honours the share mode an opener
//! asks for, so `CreateFileW(…, dwShareMode = 0, …)` on a top-level collection's
//! PDO locks every other process out of it — and it is only hidapi that never
//! asks for that, because it hardcodes `FILE_SHARE_READ|FILE_SHARE_WRITE` (in
//! `windows/hid.c`'s `open_device` and in the Rust `windows_native` backend
//! alike, so every HID library on the machine opens pads shared by default).
//!
//! ⚠ Run it with NOTHING else holding the pad — quit FlexInput and Steam first.
//! Sharing is decided by the FIRST opener's share bits, so a probe that arrives
//! second can only measure the race, not the mechanism.
//!
//!   cargo run -p flexinput-devices --bin hid_exclusive_probe -- [TARGET] [--all]
//!
//! TARGET is `VID:PID`, `VID:PID#n` (the n'th collection of that pad, 0-based), or
//! a device path quoted in full. Default target is the first Sony pad on the
//! machine. `--all` lists every HID entry with its usage page, unfiltered, and
//! stops — that is how to see whether a collection another process has locked is
//! still being reported at all. The probe takes and releases handles; it never
//! writes to a device.
//!
//! What each step answers:
//!   1. shared baseline   — do two shared opens both succeed? (Windows hands a
//!                          copy of every input report to each handle, which is
//!                          why one pad drives a game and a remapper at once.)
//!   2. exclusive open    — does the class driver accept `dwShareMode = 0`?
//!   3. are others refused? — while that handle is held, does a shared open fail,
//!                          and does hidapi fail? If yes, this is the mechanism
//!                          HidHide is otherwise needed to supply, with no driver
//!                          to install and no elevation.
//!   4. does the pad go dry? — while the lock is held, does Windows.Gaming.Input
//!                          (what `gilrs` reads, and what a modern game reads)
//!                          still get reports? WGI is not a HID library, so this
//!                          decides how much of the problem an exclusive lock
//!                          could actually cover.
//!   5. still listed?     — a lock says nothing about enumeration: other apps
//!                          still SEE the pad, they just cannot open it. That is
//!                          the user-visible cost versus masking.
//!   6. release           — everything readable again, so no step above can leave
//!                          the pad wedged.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use hidapi::HidApi;

// ── Win32 declared here rather than pulling another `windows` crate runtime
// into the process (see the workspace notes on parallel `windows` majors). ──────
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_SHARING_VIOLATION: u32 = 32;

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16, access: u32, share: u32, sec: *mut c_void,
        disposition: u32, flags: u32, template: *mut c_void,
    ) -> *mut c_void;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Name the codes this test can produce, because the number alone hides the
/// difference between "someone else has it", "HidHide is cloaking it" and
/// "the class driver refused the sharing combination".
fn err_text(code: u32) -> String {
    let name = match code {
        0 => "no error",
        ERROR_FILE_NOT_FOUND => "ERROR_FILE_NOT_FOUND",
        ERROR_PATH_NOT_FOUND => "ERROR_PATH_NOT_FOUND",
        ERROR_ACCESS_DENIED => "ERROR_ACCESS_DENIED (permissions, or HidHide cloaking)",
        ERROR_SHARING_VIOLATION => "ERROR_SHARING_VIOLATION (a share-mode refusal)",
        _ => "unrecognized code",
    };
    format!("{code} ({name})")
}

/// Open a device interface the way an HID program would, but with the share mode
/// the caller chooses — the one knob hidapi does not expose. `share = 0` is the
/// exclusive request.
fn open_raw(path: &str, share: u32) -> Result<*mut c_void, u32> {
    let w = wide(path);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            share,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        )
    };
    if h == -1isize as *mut c_void {
        let e = unsafe { GetLastError() };
        Err(if e == 0 { ERROR_ACCESS_DENIED } else { e })
    } else {
        Ok(h)
    }
}

fn close_raw(h: *mut c_void) {
    unsafe { CloseHandle(h) };
}

/// Which collection of a `VID:PID` to aim at: the first, the n'th, or the one
/// whose path contains a tag such as `Col04` (case-insensitive). The tag form is
/// what makes a two-process test reliable: a device path is full of characters
/// the shell eats, and an index shifts when another process has already locked
/// one of the collections out of the enumeration.
fn parse_spec(t: &str) -> Option<(u16, u16, Collection)> {
    let (ids, sel) = match t.split_once('@') {
        Some((ids, tag)) => (ids, Collection::Tag(tag.to_lowercase())),
        None => match t.split_once('#') {
            Some((ids, n)) => (ids, Collection::Index(n.parse::<usize>().ok()?)),
            None => (t, Collection::First),
        },
    };
    let (v, p) = ids.split_once(':')?;
    Some((
        u16::from_str_radix(v, 16).ok()?,
        u16::from_str_radix(p, 16).ok()?,
        sel,
    ))
}

enum Collection {
    First,
    Index(usize),
    Tag(String),
}

fn pick<'a>(
    candidates: &'a [(u16, u16, String)],
    vid: u16,
    pid: u16,
    sel: &Collection,
) -> Option<&'a (u16, u16, String)> {
    let mut of = candidates.iter().filter(|(v, p, _)| *v == vid && *p == pid);
    match sel {
        Collection::First => of.next(),
        Collection::Index(n) => of.nth(*n),
        Collection::Tag(tag) => of.find(|(_, _, path)| path.to_lowercase().contains(tag)),
    }
}

/// Does `gilrs` — which on Windows is Windows.Gaming.Input, not a HID library —
/// still see and read the pad while an exclusive handle is held on one of its
/// collections? `(listed, events)`, with events counted ONLY for the target pad,
/// since WGI reports every other controller on the machine too. `None` when the
/// backend can't be built at all, so the caller can tell "not blocked" from
/// "untestable".
fn wgi_streaming(vid: u16, pid: u16, secs: u64, nudge: &str) -> Option<(bool, usize)> {
    let Ok(mut rl) = gilrs::GilrsBuilder::new().with_default_filters(false).build() else {
        return None;
    };
    println!("   {nudge}");
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut seen = false;
    let mut events = 0usize;
    while Instant::now() < deadline {
        if !seen {
            seen = rl.gamepads().any(|(_, g)| {
                g.vendor_id() == Some(vid) && g.product_id() == Some(pid)
            });
        }
        while let Some(ev) = rl.next_event_blocking(Some(Duration::from_millis(25))) {
            let mine: Vec<_> = rl
                .gamepads()
                .filter(|(_, g)| g.vendor_id() == Some(vid) && g.product_id() == Some(pid))
                .map(|(id, _)| id)
                .collect();
            if mine.contains(&ev.id) {
                events += 1;
            }
        }
    }
    Some((seen, events))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list_all = args.iter().any(|a| a == "--all");
    let target = args.iter().find(|a| !a.starts_with("--")).cloned();
    // `--hold N`: take the collection exclusively and sit on it, so a second
    // process can be aimed at the same PDO while the lock is held.
    let hold: u64 = args
        .iter()
        .position(|a| a == "--hold")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let mut api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("[probe] hidapi unavailable: {e}");
            std::process::exit(1);
        }
    };

    if list_all {
        println!("[probe] every HID entry hidapi will report, unfiltered:");
        for d in api.device_list() {
            println!(
                "   {:04X}:{:04X} page={:04X} usage={:04X} {}",
                d.vendor_id(), d.product_id(), d.usage_page(), d.usage(),
                d.path().to_string_lossy()
            );
        }
        return;
    }

    // An explicit path is exact, so two processes can be aimed at one collection.
    if let Some(t) = &target {
        if t.starts_with(r"\\?\HID") {
            let vid = t
                .split("VID_")
                .nth(1)
                .and_then(|s| s.get(..4))
                .and_then(|s| u16::from_str_radix(s, 16).ok())
                .unwrap_or(0);
            let pid = t
                .split("PID_")
                .nth(1)
                .and_then(|s| s.get(..4))
                .and_then(|s| u16::from_str_radix(s, 16).ok())
                .unwrap_or(0);
            run(&mut api, vid, pid, t.clone());
            return;
        }
    }

    // Gamepad and vendor-defined collections of real pads: not our own virtuals
    // (a keyboard/mouse TLC is held by the shell, which would only measure that).
    let mut candidates: Vec<(u16, u16, String)> = api
        .device_list()
        .filter(|d| {
            let path = d.path().to_string_lossy().to_string();
            path.starts_with(r"\\?\HID#")
                && ((d.usage_page() == 1 && d.usage() == 5) || d.usage_page() >= 0xFF00)
        })
        .map(|d| (d.vendor_id(), d.product_id(), d.path().to_string_lossy().to_string()))
        .collect();
    candidates.sort();
    candidates.dedup();

    println!("[probe] pad collections worth locking:");
    for (v, p, path) in &candidates {
        println!("   {v:04X}:{p:04X} {path}");
    }

    // `VID:PID`, `VID:PID#n` or `VID:PID@Col04` names one collection of a pad.
    let spec = target.as_deref().and_then(parse_spec);
    let chosen = match &spec {
        Some((v, p, sel)) => pick(&candidates, *v, *p, sel).cloned(),
        None => candidates
            .iter()
            .find(|(v, _, _)| *v == 0x054C)
            .cloned()
            .or_else(|| candidates.first().cloned()),
    };
    let Some((vid, pid, path)) = chosen else {
        println!("[probe] nothing to lock on this machine");
        return;
    };
    if hold > 0 {
        match open_raw(&path, 0) {
            Ok(h) => {
                println!("[probe] holding {vid:04X}:{pid:04X} exclusively for {hold} s");
                std::thread::sleep(Duration::from_secs(hold));
                close_raw(h);
                println!("[probe] released");
            }
            Err(e) => println!("[probe] could not take the lock: {}", err_text(e)),
        }
        return;
    }
    run(&mut api, vid, pid, path);
}

fn run(api: &mut HidApi, vid: u16, pid: u16, path: String) {
    println!("\n[probe] target {vid:04X}:{pid:04X}\n        {path}");

    // ── 1. baseline: two shared opens, the way every HID library does it ──────
    let shared = match open_raw(&path, FILE_SHARE_READ | FILE_SHARE_WRITE) {
        Ok(h) => h,
        Err(e) => {
            println!("\n[1] shared open FAILED: {}", err_text(e));
            println!("    the collection is not openable as it stands — quit");
            println!("    FlexInput and Steam and run the probe again.");
            return;
        }
    };
    match open_raw(&path, FILE_SHARE_READ | FILE_SHARE_WRITE) {
        Ok(h) => {
            close_raw(h);
            println!("\n[1] shared open + shared open: the second one SUCCEEDED");
            println!("    (each handle gets its own copy of every input report)");
        }
        Err(e) => println!("\n[1] shared open + shared open: second refused — {}", err_text(e)),
    }
    close_raw(shared);

    // ── 2. the exclusive open itself ─────────────────────────────────────────
    let exclusive = match open_raw(&path, 0) {
        Ok(h) => {
            println!("[2] exclusive open (dwShareMode = 0): ACCEPTED");
            h
        }
        Err(e) => {
            println!("[2] exclusive open (dwShareMode = 0): refused — {}", err_text(e));
            println!("    a shared opener already holds it: sharing is decided by");
            println!("    whoever opens FIRST. Quit FlexInput and Steam, then re-run");
            println!("    to see the mechanism unopposed.");
            return;
        }
    };

    // ── 3. is anyone else refused now? ───────────────────────────────────────
    for (label, share) in [
        ("shared read+write", FILE_SHARE_READ | FILE_SHARE_WRITE),
        ("read-only shared", FILE_SHARE_READ),
        ("another exclusive", 0),
    ] {
        match open_raw(&path, share) {
            Ok(h) => {
                close_raw(h);
                println!("[3] open while locked, {label}: STILL ALLOWED");
            }
            Err(e) => println!("[3] open while locked, {label}: refused — {}", err_text(e)),
        }
    }
    // Re-find the device so hidapi gets its own path bytes rather than a lossy
    // round trip through a String.
    match api.device_list().find(|d| d.path().to_string_lossy() == path) {
        Some(d) => match api.open_path(d.path()) {
            Ok(_) => println!("[3] hidapi open_path while locked: STILL ALLOWED"),
            Err(e) => println!("[3] hidapi open_path while locked: refused — {e}"),
        },
        None => println!("[3] hidapi open_path: the collection is no longer listed"),
    }

    // ── 4. and does the pad keep streaming to a WGI consumer? ────────────────
    match wgi_streaming(vid, pid, 6, "press buttons / move sticks on the pad now") {
        None => println!("[4] gilrs unavailable: cannot tell whether WGI still streams"),
        Some((false, _)) => println!(
            "[4] WGI while locked: this target is not a gamepad WGI reads, so the \
             lock-versus-WGI question stays open (needs a pad nobody else holds)"
        ),
        Some((true, 0)) => println!(
            "[4] WGI while locked: listed but silent -> the lock starves the WGI reader, \
             and FlexInput reads pads through WGI"
        ),
        Some((true, events)) => println!(
            "[4] WGI while locked: listed and streaming ({events} events) -> an exclusive \
             HID lock does NOT stop a WGI consumer"
        ),
    }

    // ── 5. does the pad still show up in everyone's device list? ─────────────
    // By path, not by vid:pid — a locked collection of a multi-collection pad
    // leaves the others listed, which would read as "still visible".
    let _ = api.refresh_devices();
    let listed = api
        .device_list()
        .any(|d| d.path().to_string_lossy() == path);
    println!("[5] this collection still enumerated by hidapi here: {listed}");

    // ── 6. let go ────────────────────────────────────────────────────────────
    close_raw(exclusive);
    match open_raw(&path, FILE_SHARE_READ | FILE_SHARE_WRITE) {
        Ok(h) => {
            close_raw(h);
            println!("[6] released: a shared open works again");
        }
        Err(e) => println!("[6] released but a shared open still fails: {}", err_text(e)),
    }
}
