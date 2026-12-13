//! Elevated HIDMaestro helper — named-pipe server (library form).
//!
//! This is the privileged worker the unelevated app talks to. It used to live
//! only in the `hidmaestro_helper` binary; it now lives here as
//! [`run_helper_server`] so the **main app** can be its own helper: launched
//! with `--hidmaestro-helper` it re-execs elevated and calls this function,
//! instead of shipping a separate exe. The standalone bin is kept as a thin
//! wrapper for tests.
//!
//! Responsibilities the unelevated app can't do itself:
//! - driver install (`SeLoadDriverPrivilege`),
//! - `Global\` section creation (`SeCreateGlobalPrivilege`),
//! - device-node create/teardown (admin SetupAPI),
//! - **lifecycle**: watch the parent app and, when persistence is off, tear
//!   down every device if the parent dies (so virtual pads never outlive the
//!   app) and clean up orphans left by a previous crash.
//!
//! Wire protocol: `helper_ipc` newline-JSON over a named pipe.

#![cfg(windows)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::claims;
use crate::deploy::ensure_driver_installed;
use crate::helper_ipc::{DeviceInfo, Request, Response, PIPE_NAME};
use crate::install::{hidmaestro_available, installed_inf_path, installed_xusb_inf_path};
use crate::identity;
use crate::orchestrator::{
    clear_hidmaestro_devices_and_wait, create_device_node, create_own_container_node,
    create_xusb_companion_node, list_hidmaestro_devices, remove_all_hidmaestro_devices,
    remove_device_node, RemovalBatch,
    wait_for_hid_child_started,
};
use crate::shm::{InputSection, OutputSection};
use crate::Profile;

/// One-line helper diagnostic. Fires per device create/cleanup and lifecycle
/// transition (NOT per frame), so it's safe to persist. The helper runs
/// ELEVATED in a separate process, so its stderr never reaches the app's
/// console — without a file the lifecycle is unobservable. Append to
/// `flexinput-hidmaestro.log` next to the exe (best-effort) AND echo to stderr.
fn diag_log(line: &str) {
    eprintln!("{line}");
    if let Some(path) = log_file_path() {
        use std::io::Write;
        rotate_if_large(&path);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "[{}] {line}", now_stamp());
        }
    }
}

/// `flexinput-hidmaestro.log` under `%APPDATA%\FlexInput\logs`.
///
/// ⛔ **Not beside the exe.** The helper lives wherever the app was installed,
/// which for a real install is not writable — so the log either failed to open
/// or scattered files next to the binary, where nobody looks and no uninstall
/// cleans up. AppData is writable, per-user, and where the settings and crash
/// log already are.
///
/// ❗ The helper runs ELEVATED, but elevation keeps the same user profile, so
/// `%APPDATA%` resolves to the same directory the app itself writes to. That
/// would NOT hold if this ever became a service running as SYSTEM.
fn log_file_path() -> Option<std::path::PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let dir = std::path::PathBuf::from(appdata).join("FlexInput").join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("flexinput-hidmaestro.log"))
}

/// Largest the helper log may grow before one generation is rotated away.
///
/// ❗ It appends for the life of the helper and nothing else ever truncates it.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Rotate the log aside once it passes [`MAX_LOG_BYTES`], keeping one
/// generation as `.prev`.
fn rotate_if_large(path: &std::path::Path) {
    let too_big = path.metadata().map(|m| m.len() > MAX_LOG_BYTES).unwrap_or(false);
    if !too_big {
        return;
    }
    let mut prev = path.as_os_str().to_owned();
    prev.push(".prev");
    let _ = std::fs::rename(path, std::path::PathBuf::from(prev));
}

/// Coarse local timestamp (seconds since process start) for log correlation —
/// no chrono dependency; just enough to order events within a session.
fn now_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

/// A live device the helper is keeping alive: its sections (mapped) + index +
/// the FlexInput device id that owns it (for in-session reclaim).
struct LiveDevice {
    _input: InputSection,
    _output: Option<OutputSection>,
    index: u32,
    device_id: String,
    /// The controller's identity token, the last segment of every one of its
    /// devnodes' instance IDs ([`identity`]); its identity entry and its entry
    /// in the owner record ([`claims`]) go with it.
    token: String,
    /// For Xbox360/XInput pads: the XUSB companion node's instance id (under
    /// `SWD\HIDMAESTRO`), created alongside the HID node. `None` for plain-HID pads.
    companion_instance_id: Option<String>,
    /// Owning handle for the SWD XUSB companion. Dropping it REMOVES the node
    /// (default `Handle` lifetime) — this is the reliable teardown on Win10 19045
    /// (the reconnect-and-downgrade path is a cosmetic no-op there). A helper crash
    /// drops it too, so nodes never leak as un-removable ParentPresent orphans.
    _companion_handle: Option<crate::orchestrator::SwdHandle>,
    /// Owning handle for a node created in its own container under SWD
    /// (`create_own_container_node`: keyboard, mouse). Dropping it removes the
    /// node, so these never outlive the helper. `None` for ROOT nodes.
    node_handle: Option<crate::orchestrator::SwdHandle>,
    /// The claim on `index`, held while the controller lives so no other
    /// HIDMaestro program takes the index or sweeps the devices. `None` when
    /// claims couldn't be made (see [`claims::ClaimRefused::Failed`]). Last
    /// field: fields drop in order, and the claim must outlast the node handles.
    _index_claim: Option<claims::Claim>,
}

/// The HidHide masking the helper applied for the app, retained so teardown can
/// undo exactly what we changed: remove only the device ids WE added to the
/// blacklist (leaving any a user set via other tools) and, if our apply switched
/// HidHide on, switch it back off. Cleared on parent-death / shutdown so a closed
/// app never leaves a user's controllers hidden — apart from `keep`, the ids the
/// app asked to stay hidden after exit.
#[derive(Default, Clone)]
struct HidHideApplied {
    our_blacklist: Vec<String>,
    we_activated: bool,
    keep: Vec<String>,
    /// The ids of ours this helper has already replugged (see `replug_devnode`),
    /// kept while we still hide them. The software replug is for a program that
    /// had the pad open BEFORE the hide, so it is owed once per hide — not once
    /// per apply. Without this record the loop closes on itself: a replug takes
    /// the pad out of enumeration for a second, the app rebuilds its targets
    /// from what it can see and sends an empty set, which drops our entries
    /// from the blacklist, and the pad's return is then a "first" hide again —
    /// replug, gap, unhide, return, replug — the pad cycling in front of the
    /// user. A Steam Controller is the loudest case: hiding it is a SET of
    /// nodes (a puck's pad slots, the pad's own collections), and the reader's
    /// handle is one of them.
    cycled: Vec<String>,
}

/// Process-wide helper state shared between the client loop and the
/// parent-watch thread.
struct HelperState {
    devices: Mutex<HashMap<String, LiveDevice>>,
    /// HidHide masking applied on the app's behalf; `None` until first apply.
    hidhide_applied: Mutex<Option<HidHideApplied>>,
    /// True once persistence has been resolved (via `Hello`). When false the
    /// helper removes all devices on parent death / shutdown.
    persist: AtomicBool,
    /// Set when the parent process dies; the accept loop notices and exits.
    parent_gone: AtomicBool,
    /// True once the helper has run its one-time startup orphan cleanup. The app
    /// reconnects (and re-sends `Hello`) several times per session — the pipe is
    /// per-connection but this helper process persists — so the cleanup must run
    /// only on the FIRST hello, never on reconnects, or it would wipe the very
    /// devices the app just created earlier in the session.
    did_startup_cleanup: AtomicBool,
    /// The pid this helper currently serves. Updated by every `Hello` so a helper
    /// ADOPTED by a newer app (see `helper::ensure_connected`) follows that app
    /// instead of tearing down when the original parent dies. The watch thread
    /// reads this: when its watched handle signals, it only tears down if the pid
    /// that died is STILL the one we serve; otherwise it re-opens the watch for
    /// the new pid. `0` = no parent (watch idles). Guarantees ONE helper across a
    /// close→reopen / overlap instead of two fighting over device nodes.
    parent_pid: std::sync::atomic::AtomicU32,
}

impl HelperState {
    fn new() -> Self {
        HelperState {
            devices: Mutex::new(HashMap::new()),
            hidhide_applied: Mutex::new(None),
            persist: AtomicBool::new(false),
            parent_gone: AtomicBool::new(false),
            did_startup_cleanup: AtomicBool::new(false),
            parent_pid: std::sync::atomic::AtomicU32::new(0),
        }
    }

    /// Tear down every device this helper created (used on shutdown when
    /// persistence is off). Best-effort.
    fn teardown_tracked(&self) {
        if let Ok(mut devs) = self.devices.lock() {
            // One shared ALLCLASSES info set for the whole teardown — removing
            // several tracked pads (each a HID node + maybe a companion, each
            // with a HID child) otherwise re-enumerated every device in the
            // system per node, which was the bulk of the exit hang.
            let batch = RemovalBatch::new();
            for (id, dev) in devs.drain() {
                // Drop the SWD companion's held handle FIRST — that's what removes
                // the companion node (default Handle lifetime). Do it explicitly so
                // the companion is gone before we remove the HID node.
                drop(dev._companion_handle);
                // Fallback for a companion with no live handle (legacy/reclaimed).
                if let Some(cid) = &dev.companion_instance_id {
                    let _ = batch.remove(cid);
                }
                // A held SWD handle removes its node on drop; only ROOT nodes
                // need the explicit remove.
                if dev.node_handle.is_none() {
                    let _ = batch.remove(&id);
                }
                identity::delete_entry(&dev.token);
                claims::remove_controller(&dev.token);
                // The index claim goes last, with `dev`.
            }
        }
    }

    /// Undo any HidHide masking we applied: drop the device ids WE added from the
    /// blacklist (keeping any a user set elsewhere) and, if our apply switched
    /// HidHide on, switch it back off. Best-effort; runs on parent-death and clean
    /// exit, regardless of the device-persist setting. The only masking that
    /// outlives the app is `keep` — what the user's "keep hidden after exit"
    /// setting asked for; while any is kept HidHide stays on so it still applies.
    fn clear_hidhide(&self) {
        let applied = self.hidhide_applied.lock().ok().and_then(|mut g| g.take());
        let Some(applied) = applied else { return };
        let keep: std::collections::HashSet<String> =
            applied.keep.iter().map(|s| s.to_uppercase()).collect();
        let to_drop: Vec<&String> = applied
            .our_blacklist
            .iter()
            .filter(|s| !keep.contains(&s.to_uppercase()))
            .collect();
        let deactivate = applied.we_activated && keep.is_empty();
        if to_drop.is_empty() && !deactivate {
            return;
        }
        let Some(hh) = crate::hidhide::HidHide::open() else { return };
        if !to_drop.is_empty() {
            let ours: std::collections::HashSet<String> =
                to_drop.iter().map(|s| s.to_uppercase()).collect();
            let kept: Vec<String> = hh
                .blacklist()
                .into_iter()
                .filter(|s| !ours.contains(&s.to_uppercase()))
                .collect();
            hh.set_blacklist(&kept);
        }
        if deactivate {
            hh.set_active(false);
        }
        // Every node this helper has cycled: if a cycle left it not running, hand back
        // a working node rather than a pad every program believes was unplugged for
        // good. Only ids we cycled — never a node the user disabled.
        for id in applied.cycled.iter() {
            if !crate::orchestrator::devnode_needs_help(id.as_str()) {
                continue;
            }
            let rep = crate::orchestrator::revive_devnode(id.as_str());
            diag_log(&format!(
                "[helper] hidhide: teardown found {id} not running: {}",
                rep.summary()
            ));
        }
        diag_log(&format!(
            "[helper] cleared HidHide masking on teardown (kept {})",
            keep.len()
        ));
    }
}

/// Run the elevated helper server loop. Blocks until the client requests
/// shutdown, the parent process (`parent_pid`, when `Some`) dies, or the pipe
/// breaks irrecoverably.
///
/// `initial_persist` seeds the persistence flag for the window before the app's
/// `Hello` arrives; the `Hello` message is authoritative thereafter.
pub fn run_helper_server(parent_pid: Option<u32>, initial_persist: bool) {
    eprintln!(
        "[hidmaestro-helper] starting; pipe={PIPE_NAME} parent={parent_pid:?} persist={initial_persist}"
    );

    // Cross-process single-helper lock. Block until any prior helper has fully
    // exited (or died) before we touch any device — so a rapid relaunch after a
    // crash/force-kill can't run two helpers concurrently and clobber each
    // other's nodes. Held for this whole function (released on return). 10s is
    // generous vs the worst-case prior teardown; on timeout we proceed (the
    // startup clear-and-wait + per-Create reclaim are backstops).
    let _singleton = HelperSingleton::acquire(10_000);

    // Crash-recovery: if a prior reorder was interrupted (helper killed mid-
    // sequence), re-enable any XInput devnodes it left disabled before we do
    // anything else, so a user's controller can never stay dark across restarts.
    crate::orchestrator::recover_xinput_reorder();

    // Claim ownership before the first machine-wide write (the driver
    // reconcile below), as HIDMaestro's SDK does, so other HIDMaestro programs
    // see a running owner from here on and never sweep this helper's devices.
    if let Err(e) = claims::take_owner() {
        diag_log(&format!(
            "[helper] ownership claim refused (err {e}); other HIDMaestro programs may remove our devices"
        ));
    }

    // Bring the installed driver in line with this build: the vendored
    // HIDMaestro version, signed by this machine's own cert. That's how a driver
    // update reaches existing installs (nothing else replaces an installed
    // driver) and how installs signed by an earlier build's shared certs move
    // off them. Runs before the accept loop, so no device of this session exists
    // yet — but persisted nodes from earlier runs are bound to the old packages,
    // so they're cleared (and recreated later) when a reinstall is needed. Later
    // starts find the install current and only confirm no legacy cert is trusted.
    use crate::deploy::Reconcile;
    // Every program's devices, not only ours: nothing may stay bound to a
    // package being replaced. (A reinstall only happens for an older driver or
    // our own legacy signature — see `deploy::installed_driver` — and never
    // while another running program's record lists a controller.)
    let clear_devices = || {
        if !crate::orchestrator::clear_hidmaestro_devices_and_wait(std::time::Duration::from_secs(15), false) {
            diag_log("[helper] driver: device nodes still present after 15 s; reinstalling anyway");
        }
    };
    match crate::deploy::reconcile_installed_driver(clear_devices, claims::other_live_owner) {
        Reconcile::NotNeeded { legacy_certs_removed: 0 } => {}
        Reconcile::NotNeeded { legacy_certs_removed: n } => {
            diag_log(&format!("[helper] driver: withdrew {n} legacy certificate trust entries"))
        }
        Reconcile::Reinstalled { from } => diag_log(&format!(
            "[helper] driver: reinstalled (was {from:?}) with this build's HIDMaestro, signed by \
             this machine's certificate; virtual devices will be recreated"
        )),
        Reconcile::KeptNewer => diag_log(
            "[helper] driver: kept the newer HIDMaestro driver another program installed",
        ),
        Reconcile::Deferred { from, holder } => diag_log(&format!(
            "[helper] driver: install needs replacing (was {from:?}) but {holder} is using it; \
             replacing it at a start when that program isn't running"
        )),
        Reconcile::Skipped => diag_log(
            "[helper] driver: check skipped (driver half-installed, or its INFs or catalogs unreadable)",
        ),
        Reconcile::GaveUp { from } => diag_log(&format!(
            "[helper] driver: install needs replacing (was {from:?}) but automatic reinstall \
             has given up; 'Reinstall drivers' will do it"
        )),
        Reconcile::Failed { from, error } => {
            diag_log(&format!("[helper] driver: automatic reinstall (was {from:?}) failed: {error}"))
        }
    }

    let state = Arc::new(HelperState::new());
    state.persist.store(initial_persist, Ordering::SeqCst);
    if let Some(pid) = parent_pid {
        state.parent_pid.store(pid, Ordering::SeqCst);
    }

    // Watch the parent: if it exits and persistence is off, tear everything
    // down and flip `parent_gone` so the accept loop unblocks and exits. The
    // watch follows `state.parent_pid`, which a later `Hello` can re-target if a
    // newer app adopts this helper (keeps it a single shared helper).
    if let Some(pid) = parent_pid {
        let st = state.clone();
        std::thread::spawn(move || watch_parent(pid, st));
    }

    loop {
        if state.parent_gone.load(Ordering::SeqCst) {
            break;
        }
        let pipe = match NamedPipeServer::create_and_wait(PIPE_NAME, &state) {
            Ok(Some(p)) => p,
            Ok(None) => break, // parent gone while waiting
            Err(e) => {
                eprintln!("[hidmaestro-helper] pipe error: {e}; exiting");
                break;
            }
        };
        if handle_client(pipe, &state) {
            eprintln!("[hidmaestro-helper] shutdown requested");
            break;
        }
    }

    // Exit cleanup: if persistence is off, remove this helper's OWN tracked
    // devices. (Was a system-wide remove_all; scoped to tracked for the same
    // reason as parent-death teardown — a concurrently-spawned new helper's
    // fresh nodes must not be clobbered. Untracked orphans are reclaimed by the
    // next helper's startup `clear_hidmaestro_devices_and_wait`.)
    let persist_at_exit = state.persist.load(Ordering::SeqCst);
    diag_log(&format!("[helper] exit: persist={persist_at_exit}"));
    if !persist_at_exit {
        state.teardown_tracked();
        diag_log("[helper] exit cleanup (persist off): removed tracked device(s)");
        // Kept with persistence on: it names the devices left behind.
        claims::delete_own_record();
    }
    // Always undo HidHide masking on exit (independent of device persistence),
    // bar what the app asked to keep hidden.
    state.clear_hidhide();
    diag_log("[helper] stopped");
}

/// Watch the CURRENT parent process; when it dies, tear down (per persistence)
/// and stop the accept loop — UNLESS the helper was meanwhile adopted by a newer
/// app (a `Hello` updated `state.parent_pid`), in which case re-target to the new
/// pid instead of exiting. This is what guarantees a SINGLE helper across a
/// close→reopen / overlap: a newer app adopts the live helper and re-points it,
/// so the old parent's death never strands the new app's devices, and we never
/// spawn a second helper to fight the first.
fn watch_parent(initial_pid: u32, state: Arc<HelperState>) {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;

    let mut cur_pid = initial_pid;
    let mut handle = unsafe { OpenProcess(SYNCHRONIZE, 0, cur_pid) };
    if handle.is_null() {
        eprintln!("[hidmaestro-helper] could not open parent pid {cur_pid} to watch");
        return;
    }
    loop {
        // Re-target if a newer app adopted us (Hello changed the served pid).
        let served = state.parent_pid.load(Ordering::SeqCst);
        if served != 0 && served != cur_pid {
            diag_log(&format!("[helper] re-targeting parent {cur_pid} -> {served} (adopted)"));
            unsafe { CloseHandle(handle) };
            cur_pid = served;
            handle = unsafe { OpenProcess(SYNCHRONIZE, 0, cur_pid) };
            if handle.is_null() {
                // New parent already gone — loop will treat it as dead below via
                // a null handle: re-check served pid; if still this, tear down.
                eprintln!("[hidmaestro-helper] could not open adopted parent {cur_pid}");
                // Fall through: if served is still cur_pid and unopenable, exit
                // like a dead parent. Re-open attempt next iteration covers a
                // transient race.
                std::thread::sleep(std::time::Duration::from_millis(200));
                if state.parent_pid.load(Ordering::SeqCst) == cur_pid {
                    handle_parent_death(cur_pid, &state);
                    return;
                }
                continue;
            }
        }

        let r = unsafe { WaitForSingleObject(handle, 1000) };
        if r != WAIT_OBJECT_0 {
            continue; // timeout: still alive, re-check re-target + wait again
        }
        // The watched handle signalled (cur_pid exited). But if we were adopted in
        // the meantime, the death we just saw is the OLD parent's — don't tear
        // down; loop re-targets to the new served pid.
        let served_now = state.parent_pid.load(Ordering::SeqCst);
        if served_now != 0 && served_now != cur_pid {
            diag_log(&format!("[helper] watched {cur_pid} died but adopted by {served_now}; not tearing down"));
            unsafe { CloseHandle(handle) };
            cur_pid = served_now;
            handle = unsafe { OpenProcess(SYNCHRONIZE, 0, cur_pid) };
            if handle.is_null() {
                eprintln!("[hidmaestro-helper] could not open adopted parent {cur_pid}");
                if state.parent_pid.load(Ordering::SeqCst) == cur_pid {
                    handle_parent_death(cur_pid, &state);
                    return;
                }
            }
            continue;
        }
        // The app we actually serve died → tear down and stop.
        handle_parent_death(cur_pid, &state);
        unsafe { CloseHandle(handle) };
        return;
    }
}

/// React to the served parent's death: mark `parent_gone` FIRST (so the accept
/// loop's race guard rejects new work immediately — a multi-second teardown must
/// not service a new app's Create on this dying helper), then tear down our own
/// tracked devices when persistence is off, and nudge the accept loop to exit.
fn handle_parent_death(parent_pid: u32, state: &Arc<HelperState>) {
    let persist_now = state.persist.load(Ordering::SeqCst);
    state.parent_gone.store(true, Ordering::SeqCst);
    diag_log(&format!("[helper] parent {parent_pid} exited; persist={persist_now}"));
    if !persist_now {
        // Remove ONLY this helper's own tracked devices — NOT a system-wide
        // remove_all. Orphans from an abrupt prior exit are reclaimed by the next
        // helper's startup `clear_hidmaestro_devices_and_wait`.
        state.teardown_tracked();
        diag_log("[helper] removed tracked device(s) after parent death");
    }
    // Always undo HidHide masking — physical pads must never stay hidden once the
    // app is gone (unless the user's keep-hidden-after-exit setting asked for
    // it), independent of the device-persist policy.
    state.clear_hidhide();
    wake_accept_loop();
}

/// Connect-then-close our own pipe to unblock a `ConnectNamedPipe` that's
/// waiting for a client, so the accept loop can notice `parent_gone`.
fn wake_accept_loop() {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = std::ffi::OsStr::new(PIPE_NAME)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    const GENERIC_RW: u32 = 0xC000_0000;
    const OPEN_EXISTING: u32 = 3;
    let h = unsafe {
        CreateFileW(w.as_ptr(), GENERIC_RW, 0, std::ptr::null_mut(), OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if h as isize != -1 {
        unsafe { CloseHandle(h) };
    }
}

/// Returns true if the client requested shutdown.
fn handle_client(pipe: NamedPipeServer, state: &Arc<HelperState>) -> bool {
    let reader_pipe = match pipe.try_clone() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let mut writer = pipe;
    let mut reader = BufReader::new(reader_pipe);

    loop {
        if state.parent_gone.load(Ordering::SeqCst) {
            return true;
        }
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return false, // client disconnected
            Ok(_) => {}
            Err(_) => return false,
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => {
                let _ = write_response(&mut writer, &Response::err(format!("bad request: {e}")));
                continue;
            }
        };

        // RACE GUARD: the parent may have died while we were blocked in
        // read_line above. If this helper has entered its death sequence
        // (parent_gone set by watch_parent), it is about to exit and tear down —
        // it must NOT service new work, or it would accept a Create, build the
        // device, then immediately abandon it on exit. That happened on a rapid
        // relaunch: the NEW app connected to the OLD (dying) helper via the
        // fast-path Ping, its DS4 was created on the dying helper and then swept,
        // leaving only DualSense (created on the respawned helper). Reject the
        // request so the client's connection breaks and it respawns a clean
        // helper. (Re-checked here, not just at the loop top, because the wait is
        // inside read_line.)
        if state.parent_gone.load(Ordering::SeqCst) {
            let _ = write_response(
                &mut writer,
                &Response::err("helper shutting down; reconnect"),
            );
            diag_log("[helper] rejected request after parent death (race guard)");
            return true;
        }

        let (resp, shutdown) = handle_request(req, state);
        let _ = write_response(&mut writer, &resp);
        if shutdown {
            return true;
        }
    }
}

fn handle_request(req: Request, state: &Arc<HelperState>) -> (Response, bool) {
    match req {
        Request::Hello { parent_pid, persist } => {
            // Re-target the parent watch to whoever is greeting us now. On the
            // first Hello this just confirms the spawn-time pid; on a later Hello
            // from a NEWER app (adoption — see helper::ensure_connected) it
            // re-points the watch so this single helper follows the current app
            // and won't tear down when the original parent later dies. (The race
            // guard above means we only get here while still alive — parent_gone
            // unset — so adoption can't collide with our own teardown.)
            if parent_pid != 0 {
                let prev = state.parent_pid.swap(parent_pid, Ordering::SeqCst);
                if prev != parent_pid {
                    diag_log(&format!("[helper] hello: now serving parent {parent_pid} (was {prev})"));
                }
            }
            let was = state.persist.swap(persist, Ordering::SeqCst);
            // When persistence is off, remove any leftovers present right now —
            // orphans from a previous crashed run, AND devices left behind by a
            // prior persist-ON run (the persist→off transition). Drop our held
            // section handles first so the removal isn't blocked by mapped views.
            //
            // CRITICAL: only clean up on the FIRST hello of this helper's life.
            // The app reconnects + re-greets several times per session (pipe is
            // per-connection, helper persists), and a per-hello wipe would delete
            // the devices created earlier this session — observed as "DS4 created
            // then vanished, only DualSense survived". Reconnect hellos just
            // refresh the persist flag.
            let first = !state.did_startup_cleanup.swap(true, Ordering::SeqCst);
            diag_log(&format!(
                "[helper] hello: persist={persist} (was={was}) first={first}"
            ));
            if first && !persist {
                // Sweep leftovers AND wait until the system is verified clear
                // before returning Ok — so the app's first Create can't race a
                // prior (force-killed/crashed) helper that's still mid-teardown
                // and orphan a half-removed node. Idempotent vs the old helper's
                // own sweep. Bounded so a stuck node can't hang startup; an
                // un-cleared node falls to the per-Create reclaim path.
                //
                // FlexInput's leftovers only: another HIDMaestro program
                // (PadForge, say) may be running its controllers right now.
                let clear = clear_hidmaestro_devices_and_wait(std::time::Duration::from_secs(5), true);
                diag_log(&format!(
                    "[helper] hello (startup): persist off; swept leftovers, clear={clear}"
                ));
            }
            if first {
                // Identity entries a crashed or killed helper left: ours whose
                // token no devnode still carries.
                let present = list_hidmaestro_devices();
                let n = identity::sweep_stale(present.iter().map(|d| identity::token_of(&d.instance_id)));
                if n > 0 {
                    diag_log(&format!("[helper] hello (startup): removed {n} stale identity entr(y/ies)"));
                }
                // Owner records an earlier helper left when it was killed or
                // kept devices at exit.
                let n = claims::sweep_own_dead_records();
                if n > 0 {
                    diag_log(&format!("[helper] hello (startup): removed {n} stale owner record(s)"));
                }
            }
            // A live toggle changes only the EXIT policy (read at exit /
            // parent-death). It must NOT tear down a device the user is using
            // right now — toggling persist off mid-session keeps live devices and
            // simply removes them when the app closes; toggling on flips the exit
            // policy to "keep". The previous on->off teardown here yanked a live
            // controller out from under a running game, so it was removed.
            let _ = was;
            (Response::ok(), false)
        }
        Request::Ping => (
            Response::Status {
                driver_installed: hidmaestro_available(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
            false,
        ),
        Request::EnsureDriver => match ensure_driver_installed() {
            Ok(fresh) => (
                Response::Ok {
                    detail: Some(if fresh {
                        "driver installed".into()
                    } else {
                        "driver already present".into()
                    }),
                },
                false,
            ),
            Err(e) => (Response::err(format!("driver install failed: {e}")), false),
        },
        Request::EnsureUsbip => match crate::usbip_install::ensure_usbip_installed() {
            Ok(fresh) => (
                Response::Ok {
                    detail: Some(if fresh { "usbip-win2 installed".into() } else { "usbip-win2 already present".into() }),
                },
                false,
            ),
            Err(e) => (Response::err(format!("usbip-win2 install failed: {e}")), false),
        },
        Request::BindWinusb { instance_id } => match crate::winusb_bind::bind(&instance_id) {
            Ok(()) => (Response::Ok { detail: Some(format!("WinUSB installed on {instance_id}")) }, false),
            Err(e) => (Response::err(e.to_string()), false),
        },
        Request::UnbindWinusb { instance_id } => match crate::winusb_bind::unbind(&instance_id) {
            Ok(()) => (Response::Ok { detail: Some(format!("{instance_id} given back to Windows")) }, false),
            Err(e) => (Response::err(e.to_string()), false),
        },
        Request::ReinstallDriver => {
            // Live nodes can pin the driver and make /delete-driver fail, so tear
            // them all down first (the app re-creates them after this returns).
            state.teardown_tracked();
            let n = remove_all_hidmaestro_devices();
            diag_log(&format!("[helper] reinstall: removed {n} device(s) before driver swap"));
            match crate::deploy::reinstall_driver_force() {
                Ok(()) => (Response::Ok { detail: Some("driver reinstalled".into()) }, false),
                Err(e) => (Response::err(format!("driver reinstall failed: {e}")), false),
            }
        }
        Request::UninstallDriver => {
            // Live nodes pin the driver and make /delete-driver fail; tear them all
            // down first, then remove the package(s).
            state.teardown_tracked();
            let n = remove_all_hidmaestro_devices();
            diag_log(&format!("[helper] uninstall: removed {n} device(s) before driver removal"));
            match crate::deploy::uninstall_driver() {
                Ok(()) => (Response::Ok { detail: Some("driver uninstalled".into()) }, false),
                Err(e) => (Response::err(format!("driver uninstall failed: {e}")), false),
            }
        }
        Request::Create { device_id, profile_json, index_hint } => {
            (handle_create(&device_id, &profile_json, index_hint, state), false)
        }
        Request::Destroy { instance_id } => (handle_destroy(&instance_id, state), false),
        Request::ListDevices => {
            let devices = list_hidmaestro_devices()
                .into_iter()
                .map(|d| DeviceInfo {
                    instance_id: d.instance_id,
                    index: d.index,
                    vid: d.vid,
                    pid: d.pid,
                    device_id: d.device_id,
                })
                .collect();
            (Response::Devices { devices }, false)
        }
        Request::HidHideApply { blacklist, whitelist, active, keep_on_exit, release } => {
            (handle_hidhide_apply(blacklist, whitelist, active, keep_on_exit, release, state), false)
        }
        Request::RearriveXInput { device_id } => (handle_rearrive_xinput(&device_id, state), false),
        Request::AssignXInputSlot { device_id, vid, pid, slot } => {
            (handle_assign_xinput_slot(&device_id, vid, pid, slot, state), false)
        }
        Request::Shutdown => (Response::ok(), true),
    }
}

/// Apply a HidHide masking config elevated, and record what we changed so
/// teardown can undo it. Returns the read-back state (or `present: false` when
/// the HidHide driver isn't installed).
fn handle_hidhide_apply(
    blacklist: Vec<String>,
    whitelist: Vec<String>,
    active: bool,
    keep_on_exit: Vec<String>,
    release: Vec<String>,
    state: &Arc<HelperState>,
) -> Response {
    let Some(hh) = crate::hidhide::HidHide::open() else {
        diag_log("[helper] hidhide apply: driver not present");
        return Response::HidHideState {
            present: false,
            active: false,
            hidden: vec![],
            cycled: vec![],
            stuck: vec![],
            hand_replug: vec![],
        };
    };
    let was_active = hh.is_active();
    // What was already hidden before this apply: a device hidden only now may be open in
    // another program, which the hide alone doesn't close (see `replug_devnode`).
    let hidden_before: std::collections::HashSet<String> = if was_active {
        hh.blacklist().into_iter().map(|s| s.to_uppercase()).collect()
    } else {
        std::collections::HashSet::new()
    };
    // Keep FlexInput (+ the helper) able to see the pads it hides. This has to be
    // verified rather than assumed: the replug below closes the handles on the very
    // node FlexInput reads the pad through, so if HidHide did not take the whitelist
    // entry, the re-arrived node is hidden from FlexInput too — a pad the app hid and
    // can then never see again, with nothing in the log to say so. Without the replug
    // the app keeps the handles it already has, which is the lesser failure.
    let whitelisted = if whitelist.is_empty() {
        diag_log("[helper] hidhide apply: no whitelist path given — the hide would cut FlexInput off");
        false
    } else {
        let list = hh.ensure_whitelisted(&whitelist);
        let up: std::collections::HashSet<String> =
            list.iter().map(|s| s.to_uppercase()).collect();
        let missing: Vec<&String> =
            whitelist.iter().filter(|p| !up.contains(&p.to_uppercase())).collect();
        if missing.is_empty() {
            true
        } else {
            diag_log(&format!(
                "[helper] hidhide apply: HidHide did not accept the whitelist entries {missing:?} — \
                 hiding without them cuts FlexInput off, so no device will be replugged"
            ));
            false
        }
    };
    // MERGE rather than replace: a user may run HidHide with their own blacklist
    // entries from other tools. Drop only OUR previous entries, then add our new
    // ones — never clobber third-party entries. (`blacklist` is our desired set,
    // not the whole list.)
    let (prev_ours, prev_cycled): (Vec<String>, Vec<String>) = state
        .hidhide_applied
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|a| (a.our_blacklist.clone(), a.cycled.clone())))
        .unwrap_or_default();
    // Ids an earlier session kept hidden at exit count as ours too.
    let prev_set: std::collections::HashSet<String> =
        prev_ours.iter().chain(&release).map(|s| s.to_uppercase()).collect();
    let new_set: std::collections::HashSet<String> =
        blacklist.iter().map(|s| s.to_uppercase()).collect();
    let mut merged: Vec<String> = hh
        .blacklist()
        .into_iter()
        // keep entries that are neither a stale one of ours nor a fresh one of ours
        // (fresh ones are re-added below to dedup)
        .filter(|s| {
            let up = s.to_uppercase();
            !prev_set.contains(&up) && !new_set.contains(&up)
        })
        .collect();
    merged.extend(blacklist.iter().cloned());
    hh.set_blacklist(&merged);
    hh.set_active(active);
    let hidden = hh.blacklist();
    let active_now = hh.is_active();
    // Replug each Steam Controller node this apply hid for the first time, so a
    // program that already had it open - Steam, with a Steam Controller - lets go of
    // it. Only physical HID nodes (the ids are the HID instances HidHide masks), only
    // this pad kind (see `cycle_reaches_this_pad`), and only once: a device already
    // hidden is never cycled again, and the replug itself changes nothing in the list.
    // "Once" is measured across applies, not within one: the app may hand us an empty
    // set while a replugged pad is out of enumeration and then the same set again when
    // it returns, and that return is not a fresh grab by anyone.
    let cycled_before: std::collections::HashSet<String> =
        prev_cycled.iter().map(|s| s.to_uppercase()).collect();
    let replugged: Vec<String> = if active_now && whitelisted {
        ids_to_replug(&blacklist, &hidden_before, &cycled_before)
    } else {
        Vec::new()
    };
    // Freshly hidden pads a cycle would NOT bring back. Every pad but the Steam
    // Controller has been worse than leaving alone: a wired DualSense's node came
    // back `started` with problem code 0, `disable -> CR_SUCCESS | enable ->
    // CR_SUCCESS` in the log two runs running, and the pad still never returned to
    // enumeration until it was unplugged by hand. The hide itself works from here
    // on — nothing that opens the pad afterwards gets it — but a program that
    // already holds it open keeps reading it, and only a hands-on re-connect ends
    // that. So the app is told which pads it must ask the user about.
    let hand_replug: Vec<String> = if active_now {
        ids_needing_a_hand_replug(&blacklist, &hidden_before, &cycled_before)
    } else {
        Vec::new()
    };
    let mut stuck: Vec<String> = Vec::new();
    for id in &replugged {
        // How the node and its ancestors read before anything is touched, so a cycle
        // that Windows calls successful while the pad still goes away is at least
        // traceable to a rung. Only reached for the pads `cycle_reaches_this_pad` lets
        // through; for everything else the rungs were measured and do not help.
        diag_log(&format!(
            "[helper] hidhide: cycling {id}; tree before: {}",
            crate::orchestrator::devnode_chain_text(id)
        ));
        let rep = crate::orchestrator::replug_devnode(id);
        if rep.stuck() {
            stuck.push(id.clone());
            diag_log(&format!(
                "[helper] hidhide: replug of {id} FAILED: {} | tree: {}",
                rep.summary(),
                crate::orchestrator::devnode_chain_text(id),
            ));
        } else {
            diag_log(&format!("[helper] hidhide: replugged newly hidden {id}: {}", rep.summary()));
        }
    }
    // And the ids cycled by an EARLIER apply: if one of those cycles never finished,
    // the pad has been gone from every program's list, FlexInput's included, since it
    // happened, and this is the chance to fix it. (Ids cycled just now already got the
    // whole ladder above.) Only ids this helper cycled are considered, so a node the
    // user disabled by hand is left alone.
    for id in &prev_cycled {
        if !crate::orchestrator::devnode_needs_help(id) {
            continue;
        }
        let rep = crate::orchestrator::revive_devnode(id);
        if rep.stuck() {
            stuck.push(id.clone());
            diag_log(&format!(
                "[helper] hidhide: {id} was hidden and not running, and every rung failed: {} \
                 | tree: {}",
                rep.summary(),
                crate::orchestrator::devnode_chain_text(id),
            ));
        } else {
            diag_log(&format!("[helper] hidhide: recovered {id}: {}", rep.summary()));
        }
    }
    // Record what we applied (sticky `we_activated`: once we switched it on, we own
    // switching it off at teardown even if a later apply leaves it on). The cycled
    // list rides along only for ids we are STILL hiding, so a pad the user shows and
    // hides again is owed a fresh replug.
    if let Ok(mut g) = state.hidhide_applied.lock() {
        let prev_activated = g.as_ref().map(|a| a.we_activated).unwrap_or(false);
        *g = Some(HidHideApplied {
            our_blacklist: blacklist.clone(),
            we_activated: prev_activated || (active && !was_active),
            keep: keep_on_exit,
            cycled: cycled_record(&cycled_before, &replugged),
        });
    }
    diag_log(&format!(
        "[helper] hidhide apply: active={active_now} hidden={} (was_active={was_active}, \
         replugged={}, stuck={}, hand_replug={}) whitelist={whitelisted}",
        hidden.len(),
        replugged.len(),
        stuck.len(),
        hand_replug.len(),
    ));
    if !hand_replug.is_empty() {
        // Which ids, and what they are: the count alone cannot say whether the app
        // is about to nag the user about the right pad.
        diag_log(&format!("[helper] hidhide: masked without a replug: {hand_replug:?}"));
    }
    Response::HidHideState {
        present: true,
        active: active_now,
        hidden,
        cycled: replugged,
        stuck,
        hand_replug,
    }
}

/// `VID_xxxx&PID_yyyy` out of a devnode instance id. Input is upper-cased, as every
/// set here is.
fn vid_pid_of_id(id_up: &str) -> Option<(u16, u16)> {
    let at = |tag: &str| {
        let start = id_up.find(tag)? + tag.len();
        u16::from_str_radix(id_up.get(start..start + 4)?, 16).ok()
    };
    Some((at("VID_")?, at("PID_")?))
}

/// Whether a software devnode cycle is known to bring this pad back: the Steam
/// Controller's dongle and puck ids, whose nodes FlexInput has cycled for a long
/// time with the pad re-appearing on its own afterwards. For anything else the cycle
/// has only ever produced a pad that vanishes for good (see
/// [`ids_needing_a_hand_replug`]), and the escalation ladder in
/// [`crate::orchestrator::replug_devnode`] does not change that — PnP reports the
/// node running while no program can see the device any more.
fn cycle_reaches_this_pad(id_up: &str) -> bool {
    matches!(vid_pid_of_id(id_up), Some((0x28DE, 0x1302..=0x1305)))
}

/// Whether this id is a node HidHide can mask and a program can read a pad through:
/// a `HID\…` collection (wired, or a Bluetooth stack that exposes the collection
/// directly) or a `BTHHID\…` one (Windows' own Bluetooth HID). Not the `USB\…`
/// composite or interface parents above them, which HidHide cannot mask.
fn maskable_hid_node(id_up: &str) -> bool {
    id_up.starts_with("HID\\") || id_up.starts_with("BTHHID\\")
}

/// Which of this apply's ids have to be replugged by the user's hands instead: the
/// ones newly hidden (so a program may well be sitting on them already) that are
/// maskable HID nodes, have not already been cycled by this helper, and are not a
/// Steam Controller. Deliberately excludes ids already in `cycled_before`: a pad whose
/// mask survived a gap in enumeration is not a fresh grab by anyone, and nagging on
/// every apply is how the old loop read.
fn ids_needing_a_hand_replug(
    blacklist: &[String],
    hidden_before: &std::collections::HashSet<String>,
    cycled_before: &std::collections::HashSet<String>,
) -> Vec<String> {
    blacklist
        .iter()
        .filter(|id| {
            let up = id.to_uppercase();
            maskable_hid_node(&up)
                && !hidden_before.contains(&up)
                && !cycled_before.contains(&up)
                && !cycle_reaches_this_pad(&up)
        })
        .cloned()
        .collect()
}

/// Which of this apply's ids get the software replug: the ones the system was not
/// already hiding (`hidden_before`, the blacklist as it stood), among those not the
/// ones this helper already replugged while they were ours (`cycled_before`), and
/// among those only the Steam Controller's ([`cycle_reaches_this_pad`]). Non-HID ids
/// are skipped: HidHide masks HID instances, and cycling a USB composite parent
/// takes every interface under it down with it.
fn ids_to_replug(
    blacklist: &[String],
    hidden_before: &std::collections::HashSet<String>,
    cycled_before: &std::collections::HashSet<String>,
) -> Vec<String> {
    blacklist
        .iter()
        .filter(|id| {
            let up = id.to_uppercase();
            up.starts_with("HID\\")
                && cycle_reaches_this_pad(&up)
                && !hidden_before.contains(&up)
                && !cycled_before.contains(&up)
        })
        .cloned()
        .collect()
}

/// The cycled record to carry into the next apply: everything this helper has ever
/// replugged while it runs. The record's job is to keep one pad from being cycled more
/// than once in a FlexInput session: a pad the user de-selects and selects again is the
/// same pad, not a fresh grab by anyone, and cycling it again only makes it vanish a
/// second time (and restarts whatever its re-arrival triggered). It lives as long as the
/// helper does, so the next FlexInput start is owed a fresh cycle. Upper-cased, like
/// every set here.
fn cycled_record(
    cycled_before: &std::collections::HashSet<String>,
    replugged: &[String],
) -> Vec<String> {
    let mut cycled: Vec<String> = cycled_before
        .iter()
        .cloned()
        .chain(replugged.iter().map(|id| id.to_uppercase()))
        .collect();
    cycled.sort();
    cycled.dedup();
    cycled
}

fn handle_create(
    device_id: &str,
    profile_json: &str,
    index_hint: u32,
    state: &Arc<HelperState>,
) -> Response {
    let profile = match Profile::from_json(profile_json) {
        Ok(p) => p,
        Err(e) => return Response::err(format!("bad profile: {e}")),
    };
    if let Err(e) = ensure_driver_installed() {
        return Response::err(format!("driver not available: {e}"));
    }
    let inf = match installed_inf_path() {
        Some(p) => p,
        None => return Response::err("HIDMaestro INF not found after install"),
    };

    // RECLAIM (in-session): if we already track a device for this device_id,
    // return it — never create a duplicate.
    if let Ok(devs) = state.devices.lock() {
        if let Some((inst, live)) = devs.iter().find(|(_, d)| d.device_id == device_id) {
            diag_log(&format!(
                "[helper] reclaim (session) device_id={device_id} idx={} instance={inst}",
                live.index
            ));
            return Response::Created { instance_id: inst.clone(), index: live.index };
        }
    }

    // RECLAIM (cross-run): a persisted node in the system already owns this
    // device_id. Re-attach by mapping its sections at the recorded index — don't
    // create a second node.
    let existing = list_hidmaestro_devices();
    // A node that must sit in its own container (keyboard, mouse) is never
    // reclaimed across runs: its SWD node dies with the helper that held its
    // handle, so what's left is a phantom, or a ROOT node from an older build
    // sitting in the PC's container — the very thing that profile avoids. Both
    // are stale. (A live one from this session was returned above.)
    let wrong_kind = |_: &crate::orchestrator::ExistingDevice| profile.own_container;
    // Stale-descriptor guard: reclaim re-attaches a persisted node WITHOUT
    // re-applying its report descriptor, so a node created by an older build keeps
    // its old descriptor forever. We bump the profile's PID whenever the report
    // LAYOUT changes (e.g. the mouse wheel report grew 6→7 bytes for horizontal
    // scroll). If a same-device_id node exists but its USB identity no longer
    // matches the profile, it holds a STALE descriptor — reclaiming it would leave
    // the DRIVER on the old layout while the app writes the NEW report, which
    // silently broke mouse buttons after that change. Tear such nodes down here so
    // we fall through to a fresh create that enumerates the new descriptor.
    for d in existing.iter().filter(|d|
        d.device_id == device_id && !device_id.is_empty() && !d.is_companion
            && (d.vid != profile.vid || d.pid != profile.pid || wrong_kind(d)))
    {
        diag_log(&format!(
            "[helper] stale node device_id={device_id} pid {:#06x}->{:#06x}: destroying to recreate",
            d.pid, profile.pid));
        if let Some(cid) = existing.iter()
            .find(|c| c.is_companion && c.index == d.index)
            .map(|c| c.instance_id.clone())
        {
            let _ = remove_device_node(&cid);
        }
        let _ = remove_device_node(&d.instance_id);
    }
    // Match the HID gamepad node (it drives the SHM section); the XUSB companion
    // shares the same device_id/index but is a separate System-class node. Only an
    // EXACT identity match is reclaimable — a stale (destroyed above) node must not
    // be re-attached, so it isn't matched here either.
    if let Some(found) = existing
        .iter()
        .find(|d| d.device_id == device_id && !device_id.is_empty() && !d.is_companion
            && d.vid == profile.vid && d.pid == profile.pid && !wrong_kind(d))
    {
        // The node keeps the token it was created with; its version section
        // and identity entry are made again for it before its driver re-opens
        // the section.
        let token = identity::token_of(&found.instance_id).to_string();
        let index_claim = match claims::claim_index(found.index) {
            Ok(c) => Some(c),
            Err(claims::ClaimRefused::Held) => {
                diag_log(&format!(
                    "[helper] reclaim: index {} is claimed by another program; reclaiming anyway",
                    found.index
                ));
                None
            }
            Err(claims::ClaimRefused::Failed(_)) => None,
        };
        claims::add_controller(&token, found.index, device_id);
        claims::set_controller_instance(&token, &found.instance_id);
        let mut input = match InputSection::create(found.index, identity::tag(&token))
            .or_else(|_| InputSection::open(found.index))
        {
            Ok(s) => s,
            Err(e) => {
                claims::remove_controller(&token);
                return Response::err(format!("reclaim input section idx={}: {e}", found.index));
            }
        };
        if identity::is_ours(&token) {
            if let Err(e) = identity::write_entry(&token, found.index) {
                diag_log(&format!("[helper] reclaim: identity entry for {token} failed (err {e})"));
            }
        }
        // Seed a neutral, full-battery frame (same rationale as the create path)
        // so a host reading right after reclaim doesn't catch a zeroed section.
        {
            let neutral = crate::encode::encode_report(&profile, &crate::encode::GamepadState::neutral());
            let gip = if profile.requires_xusb_companion {
                Some(crate::encode::gip_from_state(&crate::encode::GamepadState::neutral()))
            } else {
                None
            };
            input.write_frame(&neutral, gip.as_ref());
        }
        let output = OutputSection::create(found.index)
            .or_else(|_| OutputSection::open(found.index))
            .ok();
        // Re-discover any surviving XUSB companion at this index (best-effort).
        // NOTE: with the held-handle lifetime model, SWD companions are removed
        // when the creating helper exits, so a cross-session survivor is not
        // expected here; we can't re-acquire its owning handle either. Kept for
        // the in-session case + any legacy ROOT companion.
        let companion_instance_id = existing
            .iter()
            .find(|d| d.is_companion && d.index == found.index)
            .map(|d| d.instance_id.clone());
        if let Ok(mut devs) = state.devices.lock() {
            devs.insert(
                found.instance_id.clone(),
                LiveDevice {
                    _input: input,
                    _output: output,
                    index: found.index,
                    device_id: device_id.to_string(),
                    token,
                    companion_instance_id,
                    _companion_handle: None,
                    node_handle: None,
                    _index_claim: index_claim,
                },
            );
        }
        // The surviving node's driver lost its section handle when the previous
        // helper exited; we just re-created the section above. Wait for the HID
        // child to be Started again before returning so the app's first writes
        // land on a listening driver — otherwise the reclaimed device can look
        // dead until another relaunch (the "fails to redeploy some" symptom).
        wait_for_hid_child_started(&found.instance_id, 5000);
        diag_log(&format!(
            "[helper] reclaim (cross-run) device_id={device_id} idx={} instance={}",
            found.index, found.instance_id
        ));
        return Response::Created { instance_id: found.instance_id.clone(), index: found.index };
    }

    // ALLOCATE a machine-wide unique index, and claim it for the controller's
    // life (see `allocate_index`).
    let (index, index_claim) = allocate_index(&existing, state, index_hint);

    // The controller's identity: every devnode of it ends in this token, and
    // the version section carries its tag. Both, and the identity entry below,
    // before any PnP work — the driver reads them at add (see `identity`). Its
    // entry in the owner record too, so another program's sweep reads its
    // devices as a running program's from the moment they appear.
    let token = identity::new_token();
    claims::add_controller(&token, index, device_id);
    let mut input = match InputSection::create(index, identity::tag(&token)) {
        Ok(s) => s,
        Err(e) => {
            claims::remove_controller(&token);
            return Response::err(format!("create input section idx={index}: {e}"));
        }
    };
    // Seed an initial NEUTRAL frame BEFORE the device node enumerates, so the very
    // first report a host can read already has centered sticks and a FULL battery.
    // The section is zeroed at create, and a zeroed Sony report decodes as battery
    // = 0 (critical) — if a host (Steam) read in the window between node-create and
    // FlexInput's first flush(), it flashed a spurious "low battery" warning. The
    // neutral encode runs `encode_extended`, which stamps battery to 100%.
    {
        let neutral = crate::encode::encode_report(&profile, &crate::encode::GamepadState::neutral());
        let gip = if profile.requires_xusb_companion {
            Some(crate::encode::gip_from_state(&crate::encode::GamepadState::neutral()))
        } else {
            None
        };
        input.write_frame(&neutral, gip.as_ref());
    }
    let output = OutputSection::create(index).ok();
    if let Err(e) = identity::write_entry(&token, index) {
        // The devnode still starts, from the index in its hardware key, but
        // without the contract: no Sony feature answers, no XInput.
        diag_log(&format!("[helper] identity entry for {token} idx={index} failed (err {e})"));
    }

    let created = if profile.own_container {
        create_own_container_node(&profile, index, device_id, &token).map(|(dev, h, restarted)| {
            diag_log(&format!(
                "[helper] own-container node {} {}",
                dev.instance_id,
                if restarted {
                    "restarted: driver installed before ControllerIndex was written"
                } else {
                    "got ControllerIndex before its driver"
                }
            ));
            (dev, Some(h))
        })
    } else {
        create_device_node(&profile, &inf.display().to_string(), index, device_id, &token).map(|dev| (dev, None))
    };
    match created {
        Ok((dev, node_handle)) => {
            // For XInput/Xbox360 profiles, also create the XUSB companion node at
            // the SAME index. The companion is the ONE XInput identity; its sibling
            // HID node carries a non-Xbox HardwareID so it doesn't publish a second
            // XInput face. Non-fatal: if the companion fails the HID gamepad still
            // works (just not via XInput).
            let mut companion_instance_id = None;
            let mut companion_handle = None;
            if profile.requires_xusb_companion {
                match installed_xusb_inf_path() {
                    Some(xusb_inf) => {
                        match create_xusb_companion_node(&profile, &xusb_inf.display().to_string(), index, &token) {
                            Ok((cid, handle)) => {
                                diag_log(&format!("[helper] created XUSB companion idx={index} instance={cid}"));
                                companion_instance_id = Some(cid);
                                companion_handle = Some(handle);
                            }
                            Err(e) => diag_log(&format!(
                                "[helper] XUSB companion create FAILED idx={index}: {e} (XInput off; HID pad still works)"
                            )),
                        }
                    }
                    None => diag_log("[helper] XUSB companion INF not found; XInput off"),
                }
            }
            // What the drivers wrote back into the version section: their
            // protocol once each started, and the value one couldn't read if a
            // start failed. A companion protocol means it started under the
            // contract, which is also when it registers its XInput interface.
            let half = input.driver_half();
            // 2.1.0's signal gate: the drivers set their capability once their
            // hosts count themselves; a 0 here means every frame still signals.
            let gate = match input.signal_caps() {
                Some((driver, companion)) => format!(", signal gate driver {driver} companion {companion}"),
                None => ", no signal gate".to_string(),
            };
            claims::set_controller_instance(&token, &dev.instance_id);
            if let Ok(mut devs) = state.devices.lock() {
                devs.insert(
                    dev.instance_id.clone(),
                    LiveDevice {
                        _input: input,
                        _output: output,
                        index,
                        device_id: device_id.to_string(),
                        token: token.clone(),
                        companion_instance_id: companion_instance_id.clone(),
                        _companion_handle: companion_handle,
                        node_handle,
                        _index_claim: index_claim,
                    },
                );
            }
            diag_log(&format!(
                "[helper] created device_id={device_id} vid={:04x} pid={:04x} idx={index} instance={}",
                profile.vid, profile.pid, dev.instance_id
            ));
            if let Some(h) = half {
                let [major, minor, patch] = h.driver_version;
                let companion = if companion_instance_id.is_some() {
                    format!(
                        ", companion protocol {} config error {}",
                        h.companion_protocol, h.companion_config_error
                    )
                } else {
                    String::new()
                };
                diag_log(&format!(
                    "[helper] contract idx={index} token={token}: driver {major}.{minor}.{patch} protocol {} \
                     config error {}{companion}{gate}",
                    h.driver_protocol, h.driver_config_error
                ));
            }
            Response::Created { instance_id: dev.instance_id, index }
        }
        Err(e) => {
            identity::delete_entry(&token);
            claims::remove_controller(&token);
            diag_log(&format!("[helper] create FAILED device_id={device_id} idx={index}: {e}"));
            Response::err(format!("create device node: {e}"))
        }
    }
}

/// Pick the lowest controller index not in use, and claim it. In use: present in
/// the system (`existing`, any program's), held by us this session, served by
/// another HIDMaestro program's owner pipe, or claimed by one — a create of
/// theirs in flight, before its devnode exists. `index_hint` is the app's legacy
/// per-kind number, tried first to keep a stable choice when free.
///
/// The claim comes back with the index. Where claims can't be made at all the
/// index comes back without one, chosen as before claims.
fn allocate_index(
    existing: &[crate::orchestrator::ExistingDevice],
    state: &Arc<HelperState>,
    index_hint: u32,
) -> (u32, Option<claims::Claim>) {
    use std::collections::HashSet;
    let mut used: HashSet<u32> = existing.iter().map(|d| d.index).collect();
    if let Ok(devs) = state.devices.lock() {
        for d in devs.values() {
            used.insert(d.index);
        }
    }
    for i in std::iter::once(index_hint).chain(0..claims::INDEX_LIMIT) {
        if used.contains(&i) || claims::legacy_owner_holds(i) {
            continue;
        }
        match claims::claim_index(i) {
            Ok(claim) => return (i, Some(claim)),
            Err(claims::ClaimRefused::Held) => continue,
            Err(claims::ClaimRefused::Failed(_)) => return (i, None),
        }
    }
    (index_hint, None)
}

/// Re-arrive our own virtual XInput device's XUSB companion so it re-acquires an
/// XInput slot (lowest free). Disables then re-enables the companion devnode; the
/// re-enable is guaranteed (a disabled companion is useless to us). Only ever
/// touches our own SWD companion node — never the user's physical controllers.
fn handle_rearrive_xinput(device_id: &str, state: &Arc<HelperState>) -> Response {
    let companion = state.devices.lock().ok().and_then(|devs| {
        devs.values()
            .find(|d| d.device_id == device_id)
            .and_then(|d| d.companion_instance_id.clone())
    });
    let Some(companion) = companion else {
        return Response::err(format!(
            "no XUSB companion tracked for device_id={device_id} (not an XInput pad, or not ours)"
        ));
    };
    // Disable, brief settle, then ALWAYS re-enable (even if disable failed, the
    // enable is a harmless no-op; if disable succeeded the enable is mandatory).
    if let Err(e) = crate::orchestrator::set_devnode_enabled(&companion, false) {
        diag_log(&format!("[helper] rearrive: disable {companion} failed: {e}"));
        // Try to ensure it's enabled and bail.
        let _ = crate::orchestrator::set_devnode_enabled(&companion, true);
        return Response::err(format!("disable failed: {e}"));
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    match crate::orchestrator::set_devnode_enabled(&companion, true) {
        Ok(()) => {
            diag_log(&format!("[helper] rearrived XInput companion {companion} (device_id={device_id})"));
            Response::ok()
        }
        Err(e) => {
            diag_log(&format!("[helper] rearrive: RE-ENABLE {companion} FAILED: {e} — retrying"));
            // Retry the re-enable a few times; leaving our own companion disabled
            // would silently kill the virtual pad.
            for _ in 0..5 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if crate::orchestrator::set_devnode_enabled(&companion, true).is_ok() {
                    return Response::ok();
                }
            }
            Response::err(format!("re-enable failed: {e}"))
        }
    }
}

/// Force an XInput device onto an exact player `slot` via the ordered-reorder
/// engine. Resolves the target devnode from `device_id` (our virtual, via its
/// tracked XUSB companion) or, failing that, from `vid`/`pid` (a physical Xbox's
/// XUSB node). Unlike [`handle_rearrive_xinput`] this can DISPLACE a physical
/// controller, so it relies on the engine's persisted watchdog (every devnode is
/// re-enabled on completion, on error, and on the next helper startup).
fn handle_assign_xinput_slot(
    device_id: &str,
    vid: Option<u16>,
    pid: Option<u16>,
    slot: usize,
    state: &Arc<HelperState>,
) -> Response {
    // Our own tracked virtual companions (SWD\HIDMAESTRO XUSB nodes) — these hold
    // an XInput slot but carry no `&IG_` tag, so the device-tree scan can't find
    // them; we must add them to the participant set explicitly.
    let companions: Vec<String> = state
        .devices
        .lock()
        .ok()
        .map(|devs| devs.values().filter_map(|d| d.companion_instance_id.clone()).collect())
        .unwrap_or_default();

    // Resolve the target slot-holder devnode. Prefer our own tracked companion for
    // `device_id`; otherwise locate a physical Xbox XUSB node by VID/PID.
    let target = state
        .devices
        .lock()
        .ok()
        .and_then(|devs| {
            devs.values()
                .find(|d| d.device_id == device_id)
                .and_then(|d| d.companion_instance_id.clone())
        })
        .or_else(|| match (vid, pid) {
            (Some(v), Some(p)) => crate::orchestrator::physical_xinput_devnode_for_vid_pid(v, p),
            _ => None,
        });

    let Some(target) = target else {
        return Response::err(format!(
            "could not resolve an XInput devnode for device_id={device_id} (vid={vid:?} pid={pid:?})"
        ));
    };

    // Participant set = physical XInput devnodes (the `&IG_`-tagged USB nodes, with
    // our own ROOT/HIDMaestro nodes filtered out) ∪ our tracked companions. The
    // reorder de-dups and guarantees the target is present.
    let physicals: Vec<String> = crate::orchestrator::present_xinput_devnodes()
        .into_iter()
        .filter(|id| {
            let up = id.to_ascii_uppercase();
            !up.starts_with("ROOT\\") && !up.contains("HIDMAESTRO")
        })
        .collect();
    let mut participants = physicals;
    participants.extend(companions);

    diag_log(&format!(
        "[helper] reorder participants={participants:?} target={target} slot={slot}"
    ));
    match crate::orchestrator::reorder_xinput_slots(&participants, &target, slot) {
        Ok(()) => {
            diag_log(&format!("[helper] assigned {target} to XInput slot {slot} (device_id={device_id})"));
            Response::ok()
        }
        Err(e) => Response::err(format!("assign slot {slot} for {device_id}: {e}")),
    }
}

fn handle_destroy(instance_id: &str, state: &Arc<HelperState>) -> Response {
    // Pull the tracked device first so we can also remove its XUSB companion.
    let tracked = state.devices.lock().ok().and_then(|mut devs| devs.remove(instance_id));
    // The identity entry, the record entry and the index claim outlive the
    // devnodes by a moment at most — no other program takes the index while
    // they're still leaving.
    let token = identity::token_of(instance_id);
    let forget = |index_claim: Option<claims::Claim>| {
        if identity::is_ours(token) {
            identity::delete_entry(token);
        }
        claims::remove_controller(token);
        drop(index_claim);
    };
    let mut index_claim = None;
    if let Some(mut dev) = tracked {
        index_claim = dev._index_claim.take();
        // Drop the SWD companion's held handle — that removes the companion node
        // (default Handle lifetime). Fallback to an explicit remove for a
        // legacy/reclaimed companion with no live handle.
        dev._companion_handle.take();
        if let Some(cid) = &dev.companion_instance_id {
            let _ = remove_device_node(cid);
        }
        // An own-container node goes the same way: its handle is the node.
        if dev.node_handle.take().is_some() {
            forget(index_claim);
            return Response::Ok { detail: Some("removed=true".into()) };
        }
    }
    let removed = match remove_device_node(instance_id) {
        Ok(g) => g,
        Err(e) => return Response::err(format!("remove device: {e}")),
    };
    forget(index_claim);
    Response::Ok { detail: Some(format!("removed={removed}")) }
}

fn write_response(pipe: &mut NamedPipeServer, resp: &Response) -> std::io::Result<()> {
    let line = crate::helper_ipc::encode_line(resp);
    pipe.write_all(line.as_bytes())?;
    pipe.flush()
}

// ── Minimal blocking named-pipe SERVER (Win32) ──────────────────────────────
struct NamedPipeServer {
    handle: *mut c_void,
}
unsafe impl Send for NamedPipeServer {}

const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
const PIPE_WAIT: u32 = 0x0000_0000;
const PIPE_UNLIMITED_INSTANCES: u32 = 255;
const INVALID_HANDLE_VALUE: isize = -1;

/// SECURITY_ATTRIBUTES layout (matches Win32; only the pointer matters here).
#[repr(C)]
struct SecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: i32,
}

const SDDL_REVISION_1: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string_sd: *const u16,
        revision: u32,
        sd: *mut *mut c_void,
        sd_size: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(h: *mut c_void) -> *mut c_void;
}

/// Self-freeing security descriptor + the `SECURITY_ATTRIBUTES` that points at
/// it. Built from an SDDL string. The helper runs elevated, so a pipe created
/// with the *default* DACL is only openable by other high-integrity / admin
/// processes — the unelevated app then fails `CreateFileW` with ERROR_ACCESS_
/// DENIED (os error 5), which is exactly the "dead devices on a normal launch"
/// bug. We instead grant the pipe to all authenticated users and label it Low
/// integrity so a medium-IL (normal) client can connect.
struct PipeSecurity {
    sd: *mut c_void,
    attrs: SecurityAttributes,
}

impl PipeSecurity {
    /// Build from SDDL. Returns `None` if the conversion fails (caller then
    /// falls back to a null/default descriptor — admin-launched still works).
    fn from_sddl(sddl: &str) -> Option<Self> {
        let w = wide(sddl);
        let mut sd: *mut c_void = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return None;
        }
        let attrs = SecurityAttributes {
            n_length: std::mem::size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: sd,
            b_inherit_handle: 0,
        };
        Some(PipeSecurity { sd, attrs })
    }

    fn as_ptr(&mut self) -> *mut c_void {
        &mut self.attrs as *mut SecurityAttributes as *mut c_void
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        if !self.sd.is_null() {
            unsafe { LocalFree(self.sd) };
        }
    }
}

/// Pipe security: DACL grants GENERIC_ALL to Authenticated Users (AU) and the
/// local SYSTEM (SY); SACL sets a Low mandatory label (LW) so a medium-IL
/// client isn't blocked by the integrity check. This lets the normally-launched
/// (unelevated) app talk to the elevated helper.
const PIPE_SDDL: &str = "D:(A;;GA;;;AU)(A;;GA;;;SY)S:(ML;;NW;;;LW)";

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        name: *const u16, open_mode: u32, pipe_mode: u32, max_instances: u32,
        out_buf: u32, in_buf: u32, default_timeout: u32, sec: *mut c_void,
    ) -> *mut c_void;
    fn ConnectNamedPipe(h: *mut c_void, ovl: *mut c_void) -> i32;
    fn DisconnectNamedPipe(h: *mut c_void) -> i32;
    fn ReadFile(h: *mut c_void, buf: *mut u8, len: u32, read: *mut u32, ovl: *mut c_void) -> i32;
    fn WriteFile(h: *mut c_void, buf: *const u8, len: u32, written: *mut u32, ovl: *mut c_void) -> i32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn DuplicateHandle(
        sp: *mut c_void, s: *mut c_void, tp: *mut c_void, t: *mut *mut c_void,
        a: u32, inh: i32, opt: u32,
    ) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateFileW(
        name: *const u16, access: u32, share: u32, sec: *mut c_void,
        disposition: u32, flags: u32, template: *mut c_void,
    ) -> *mut c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    fn CreateMutexW(sec: *mut c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
    fn ReleaseMutex(h: *mut c_void) -> i32;
}

/// Cross-process single-helper lock. Only one helper may perform device
/// operations at a time; a freshly-spawned helper BLOCKS here until any prior
/// helper has fully exited (releasing the mutex) or died (Windows marks the
/// mutex abandoned, which still grants ownership). This is what makes an abrupt
/// prior exit safe regardless of timing: without it, `PIPE_UNLIMITED_INSTANCES`
/// lets a dying old helper and a new one run concurrently, so the old helper's
/// late teardown (or a reused ROOT-node index) could clobber the new helper's
/// freshly-created devices. Acquired before any sweep/create; released on drop.
struct HelperSingleton {
    handle: *mut c_void,
}

impl HelperSingleton {
    /// Acquire the global helper lock, waiting up to `wait_ms` for a prior holder
    /// to release. Returns `None` only if the mutex can't be created at all
    /// (should never happen); a timeout still returns the guard (we proceed
    /// rather than strand the user — the startup `clear_and_wait` + per-Create
    /// reclaim remain as backstops). `Global\` so it spans sessions/elevation.
    fn acquire(wait_ms: u32) -> Option<Self> {
        const WAIT_OBJECT_0: u32 = 0;
        const WAIT_ABANDONED: u32 = 0x0000_0080;
        let name = wide(r"Global\FlexInputHIDMaestroHelperLock");
        let h = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if h.is_null() {
            eprintln!("[hidmaestro-helper] CreateMutexW failed: {}", unsafe { GetLastError() });
            return None;
        }
        let r = unsafe { WaitForSingleObject(h, wait_ms) };
        match r {
            WAIT_OBJECT_0 => diag_log("[helper] acquired singleton lock"),
            WAIT_ABANDONED => diag_log("[helper] acquired singleton lock (prior holder died)"),
            _ => diag_log(&format!(
                "[helper] singleton lock wait timed out (r={r:#x}); proceeding anyway"
            )),
        }
        Some(HelperSingleton { handle: h })
    }
}

impl Drop for HelperSingleton {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl NamedPipeServer {
    /// Create a pipe instance and block until a client connects. Returns
    /// `Ok(None)` if the parent went away while we were waiting (so the caller
    /// exits the loop instead of handling a phantom client).
    fn create_and_wait(name: &str, state: &Arc<HelperState>) -> std::io::Result<Option<Self>> {
        let w = wide(name);
        // Grant access to the unelevated app (see PIPE_SDDL). If building the SD
        // fails for any reason, fall back to the default (null) descriptor — an
        // admin-launched app still connects, matching the old behavior.
        let mut sec = PipeSecurity::from_sddl(PIPE_SDDL);
        let sec_ptr = sec.as_mut().map(|s| s.as_ptr()).unwrap_or(std::ptr::null_mut());
        let h = unsafe {
            CreateNamedPipeW(
                w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                sec_ptr,
            )
        };
        if h as isize == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
        }
        let server = NamedPipeServer { handle: h };
        let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            // ERROR_PIPE_CONNECTED (535) — a client connected between create and
            // ConnectNamedPipe — is success.
            if e != 535 {
                return Err(std::io::Error::from_raw_os_error(e as i32));
            }
        }
        // If the parent died (the watch thread woke us via a throwaway connect),
        // report no client so the loop exits.
        if state.parent_gone.load(Ordering::SeqCst) {
            return Ok(None);
        }
        Ok(Some(server))
    }

    fn try_clone(&self) -> std::io::Result<NamedPipeServer> {
        const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
        let mut dup: *mut c_void = std::ptr::null_mut();
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(), self.handle, GetCurrentProcess(),
                &mut dup, 0, 0, DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
        }
        Ok(NamedPipeServer { handle: dup })
    }
}

impl std::io::Read for NamedPipeServer {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let ok = unsafe { ReadFile(self.handle, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            if e == 109 || e == 233 {
                // BROKEN_PIPE / PIPE_NOT_CONNECTED → EOF.
                return Ok(0);
            }
            return Err(std::io::Error::from_raw_os_error(e as i32));
        }
        Ok(n as usize)
    }
}

impl std::io::Write for NamedPipeServer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let ok = unsafe { WriteFile(self.handle, buf.as_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) };
        if ok == 0 {
            return Err(std::io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
        }
        Ok(n as usize)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for NamedPipeServer {
    fn drop(&mut self) {
        unsafe {
            DisconnectNamedPipe(self.handle);
            CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> std::collections::HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    const PAD: &str = r"HID\VID_28DE&PID_1304&MI_02&COL01\8&66A53BD&0&0000";
    const SLOT: &str = r"HID\VID_28DE&PID_1304&MI_03&COL01\8&66A53BD&0&0002";

    /// A wired DualSense's node, exactly as SetupAPI reported it on the machine this
    /// behaviour was settled on: one top-level collection per interface, so the
    /// collection's PDO is `HID\…&MI_03` with no `&ColNN`.
    const SONY: &str = r"HID\VID_054C&PID_0CE6&MI_03\8&E0337B5&0&0000";
    const SONY_EDGE: &str = r"HID\VID_054C&PID_0DF2&MI_03\4&35A48F2&0&0000";

    /// A pad the system was not hiding gets the software replug, so a program that
    /// already had it open (Steam, with a Steam Controller) lets go of it.
    #[test]
    fn a_node_hidden_for_the_first_time_is_replugged() {
        let got = ids_to_replug(&[PAD.into()], &set(&[]), &set(&[]));
        assert_eq!(got, vec![PAD]);
    }

    /// A node HidHide already hides is not cycled again: nothing had the pad open
    /// that the hide did not already refuse.
    #[test]
    fn a_node_already_hidden_is_left_alone() {
        let got = ids_to_replug(&[PAD.into()], &set(&[PAD]), &set(&[]));
        assert!(got.is_empty());
    }

    /// The cycle users reported: FlexInput replugs the pad, the replug takes it out
    /// of enumeration for a moment, the app's targets go empty and its entries leave
    /// the blacklist, and the pad's return looks like a hide of a VISIBLE device
    /// again. The cycled record is what keeps that second hide from replugging, and
    /// with it the pad stops appearing and disappearing every couple of seconds.
    #[test]
    fn a_node_this_session_already_cycled_is_not_cycled_twice() {
        // Apply 1: fresh hide of a whole puck → both nodes cycled.
        let first = ids_to_replug(&[PAD.into(), SLOT.into()], &set(&[]), &set(&[]));
        assert_eq!(first.len(), 2);
        // The gap: the app sends an empty set, our entries leave the blacklist.
        // Apply 2: the pad is back and the puck is hidden again. The record from
        // apply 1 says these nodes were cycled a second ago → nobody grabbed them.
        let again = ids_to_replug(&[PAD.into(), SLOT.into()], &set(&[]), &set(&[PAD, SLOT]));
        assert!(again.is_empty(), "the pad's return is not a fresh grab: {again:?}");
    }

    /// De-selecting a pad and selecting it again is the same case: the record survives
    /// the pad leaving the target set, so one pad is cycled once per FlexInput session
    /// and not once per selection. Whatever opened the pad while it was shown is what
    /// the mask refuses from here on; cycling it a second time only takes the pad away
    /// from the user again.
    #[test]
    fn showing_a_pad_and_hiding_it_again_does_not_cycle_it_twice() {
        // A first hide of both nodes: both cycled, both carried in the record.
        let rec = cycled_record(&set(&[]), &[PAD.into(), SLOT.into()]);
        assert_eq!(rec.len(), 2, "both cycled, so both carried");
        // The user de-selects the pad: nothing is hidden, and the record STAYS.
        let rec: std::collections::HashSet<String> =
            cycled_record(&rec.iter().cloned().collect(), &[]).into_iter().collect();
        assert_eq!(rec.len(), 2, "a session's cycle is owed once, not per selection");
        // Selecting it again therefore cycles nothing.
        let got = ids_to_replug(&[PAD.into()], &set(&[]), &rec);
        assert!(got.is_empty(), "re-selecting is not a fresh grab: {got:?}");
        // Nor is it asked about: it is a Steam Controller, which the cycle does reach.
        assert!(ids_needing_a_hand_replug(&[PAD.into()], &set(&[]), &rec).is_empty());
    }

    /// Only HID nodes are cycled: HidHide masks those, and disabling a USB composite
    /// parent takes every interface under it — the puck's own, and the pads on it —
    /// down with it.
    #[test]
    fn a_usb_parent_node_is_never_cycled() {
        let parent = r"USB\VID_28DE&PID_1304\FXB9962502F17";
        let got = ids_to_replug(&[parent.into(), PAD.into()], &set(&[]), &set(&[]));
        assert_eq!(got, vec![PAD]);
    }

    /// The bug that settled this: hiding a wired DualSense cycled its node, PnP
    /// answered `disable -> CR_SUCCESS | enable -> CR_SUCCESS` and left the node
    /// started with problem code 0, and the pad never came back to FlexInput until it
    /// was unplugged. So a pad the cycle is not known to bring back is never cycled.
    #[test]
    fn a_pad_no_cycle_reaches_is_never_cycled() {
        let got = ids_to_replug(&[SONY.into(), SONY_EDGE.into()], &set(&[]), &set(&[]));
        assert!(got.is_empty(), "a cycle that cannot bring the pad back: {got:?}");
        // The Steam Controller's ids still are, both dongle and puck range.
        let got = ids_to_replug(&[PAD.into(), SONY.into()], &set(&[]), &set(&[]));
        assert_eq!(got, vec![PAD]);
    }

    /// …and the fresh hide of such a pad is what the user is asked to re-connect:
    /// masked from anything that opens it from now on, but still feeding whatever
    /// already had it open.
    #[test]
    fn a_freshly_masked_pad_asks_for_a_hand_replug() {
        let got = ids_needing_a_hand_replug(&[SONY.into()], &set(&[]), &set(&[]));
        assert_eq!(got, vec![SONY]);
        // Already hidden: nothing new grabbed the pad, so nothing to ask.
        assert!(ids_needing_a_hand_replug(&[SONY.into()], &set(&[SONY]), &set(&[])).is_empty());
        // Already cycled by this helper: asking again every apply is the old loop.
        assert!(ids_needing_a_hand_replug(&[SONY.into()], &set(&[]), &set(&[SONY])).is_empty());
        // A Steam Controller is cycled in software instead, not asked about.
        assert!(ids_needing_a_hand_replug(&[PAD.into()], &set(&[]), &set(&[])).is_empty());
        // A USB parent is not masked at all, so it is nobody's business to re-plug.
        let parent = r"USB\VID_054C&PID_0CE6\6&1824F623&0&2";
        assert!(ids_needing_a_hand_replug(&[parent.into()], &set(&[]), &set(&[])).is_empty());
    }

    /// A Bluetooth pad's collection is asked about too: Windows exposes it as
    /// `BTHHID\…`, or as a `HID\{class-guid}…` node, and neither is cycled, so the
    /// user has to hear about it in the same way.
    #[test]
    fn a_bluetooth_pad_is_asked_about_as_well() {
        let bt = r"BTHHID\VID_054C&PID_0CE6\7&1234abcd&0&0002";
        let got = ids_needing_a_hand_replug(&[bt.into()], &set(&[]), &set(&[]));
        assert_eq!(got, vec![bt]);
        // Its `BTHENUM` parent is not a maskable node, so it is not asked about.
        let parent = r"BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&0CE6\8&ABC&0&C"
            .to_string();
        assert!(ids_needing_a_hand_replug(&[parent], &set(&[]), &set(&[])).is_empty());
    }

    /// Every HID node this apply hides for the first time is accounted for exactly
    /// once: cycled in software, or handed to the user. Neither list is allowed to
    /// leave a masked pad unmentioned.
    #[test]
    fn a_fresh_hide_is_split_between_the_two_lists() {
        let ids = [PAD.into(), SONY.into(), SONY_EDGE.into()];
        let cycled = ids_to_replug(&ids, &set(&[]), &set(&[]));
        let hand = ids_needing_a_hand_replug(&ids, &set(&[]), &set(&[]));
        assert_eq!(cycled, vec![PAD]);
        assert_eq!(hand, vec![SONY, SONY_EDGE]);
        let both: usize = cycled
            .iter()
            .filter(|c| hand.iter().any(|h| h.to_uppercase() == c.to_uppercase()))
            .count();
        assert_eq!(both, 0, "a pad cannot be both cycled and asked about");
    }

    /// SetupAPI writes ids in whatever case it pleads, and every set here is
    /// upper-cased: the id from the blacklist is compared, not matched verbatim.
    #[test]
    fn the_sets_compare_case_insensitively() {
        let lower = PAD.to_lowercase();
        let got = ids_to_replug(&[lower.clone()], &set(&[PAD]), &set(&[]));
        assert!(got.is_empty(), "already hidden, whatever case it arrives in");
        let got = ids_to_replug(&[lower.clone()], &set(&[]), &set(&[PAD]));
        assert!(got.is_empty(), "already cycled, whatever case it arrives in");
        let got = ids_to_replug(&[lower.clone()], &set(&[]), &set(&[]));
        assert_eq!(got, vec![lower], "a lowercase id is still a HID node");
    }
}
