# FlexInput Devices Reference

## Overview

FlexInput handles two categories of devices:
- **Physical devices** - Gamepads, MIDI controllers connected to the system
- **Virtual devices** - Emulated outputs (Xbox 360, DualShock 4, keyboard/mouse) created via HIDMaestro driver

The device system bridges raw hardware input to the signal graph through `device.source` nodes and routes processed signals back to hardware through `device.sink` nodes.

---

## Physical Device Backends (`crates/devices`)

### Backend Abstraction

```rust
pub trait DeviceBackend: Send {
    fn poll(&mut self) -> Vec<PhysicalDevice>;
    fn name(&self) -> &str;
}
```

Each backend implements this trait to provide device enumeration and signal polling.

### Supported Backends

#### 1. gilrs Backend (`gilrs_backend.rs`)

**Primary backend for game controllers.** Supports:
- Xbox 360/One (XInput)
- DualShock 4
- DualSense
- Switch Pro Controller
- Generic HID gamepads

**Device Identification:**
```rust
pub struct PhysicalDevice {
    pub id: String,                    // "gilrs:{family}:{instance}"
    pub name: String,
    pub vid: u16,                      // Vendor ID
    pub pid: u16,                      // Product ID
    pub kind: ControllerKind,          // XInput, DS4, DualSense, etc.
    pub is_connected: bool,
}

// crates/devices/src/identification.rs
pub enum ControllerKind {
    XInput,
    DualShock4,   // NOT "DS4"
    DualSense,
    SwitchPro,
    Generic,
    MidiIn,
    MidiOut,
}
// Detected via `ControllerKind::detect(name, vid, pid)` — VID/PID is authoritative
// when available, name-sniffing is the fallback.
```

**Signal Polling:**
- Called at `polling_hz` (configurable 500-4000 Hz)
- Returns `HashMap<(device_id, pin_id), Signal>` for all active pins
- Deadzone applied to analog sticks based on device calibration

#### 2. SDL3 Backend (`sdl_backend.rs`)

**Fallback for controllers with special features:**
- Gyroscope (DS4, DualSense, Switch Pro)
- Accelerometer
- Extra buttons (paddles, touchpad clicks)
- Adaptive triggers (DualSense)

**Why separate backend?**
- gilrs doesn't expose all SDL3 features consistently
- SDL3 provides direct access to motion sensors
- Filtered to avoid duplicates with gilrs devices

#### 3. MIDI Backend (`midi/`)

Device ids are `midi_in:{port}` and `midi_out:{port}` (midir, WinMM). Split in
four: `mod.rs` (the `MidiBackend` — port list, open/close, poll, send, Learn),
`decode.rs` (bytes → bus pins, per In port), `encode.rs` (bus pins → bytes, per
Out port) and `guard.rs` (the loop guard).

**Every message family**, as `midi:` pins whose grammar lives in
`flexinput_core::midi` (see `PATCH_FORMATS.md` → *MIDI pin ids*): notes with
their velocity, poly aftertouch, 7-bit and 14-bit CC, NRPN / RPN, pitch bend,
channel pressure, program change, transport (start / stop / continue, plus the
derived `playing` state and clock-derived `bpm`) and exact-match SysEx. Every
channel message also has an any-channel twin (`midi:cc:*:7`) the backend fills
alongside the channel's own pin.

- **Sparse.** A port publishes only the pins away from rest; a reader that finds
  a MIDI pin absent reads its rest value (`midi::rest_value_for_id`). Emitting
  all 16 × 128 × several types every tick is what the old CC-only backend
  couldn't afford.
- **Latched.** MIDI is events and the engine samples: a note on+off inside one
  poll still reads down for that poll, and a pulse (program change, transport,
  SysEx) holds for at least two polls / 10 ms so press-mode timing sees it.
- **Opened only while used.** A port opens when a node on some tab uses it (the
  app's pinned set) and closes when none does — on legacy WinMM an open port is
  locked away from every other program.
- **Learn** on a MIDI In node adds a pin for each message the port receives
  while it is on (a 14-bit pair or an NRPN arrives as one pin, not its halves).
  A note — learned or added by hand, on a MIDI In/Out node or a Splitter /
  Collector — comes with its velocity and aftertouch pins. Legacy `cc_<n>` /
  `pitch_bend` pins on older patches keep working, as any-channel aliases.
- **Flush** in a MIDI In node's header releases every note the port still
  holds, with its velocity, aftertouch and the channels' pressure — for notes
  whose Note Off never came (a keyboard unplugged mid-chord). Controllers, bend
  and transport are left where they are.

**Loop guard** (`guard.rs`), for a patch whose MIDI In and MIDI Out are the same
port: each Out port fingerprints what it sends; an In port that is paired with
it drops an arriving message matching an unconsumed fingerprint (echo cancel).
Pairs are **seeded** by matching port names, **confirmed** by echoes actually
seen coming back, and **demoted** when plenty is sent and nothing returns (two
separate ports after all). A runaway loop of discrete events trips the
**breaker**, which mutes the Out port until it is unmuted — from the MIDI Out
node or Settings → MIDI. ⚠ Never drop a midir connection while holding the
guard lock: its callback takes the same lock.

#### 4. Joy-Con 2 Backend (`joycon2_backend.rs`)

**Switch 2 controllers over FlexInput's own BLE stack.** Device IDs are
`jc2:{kind}:{instance}`.

Behind the `joycon2` cargo feature (default on), pushed after SDL. No dedup is
needed against gilrs or SDL: these controllers expose no HID-over-GATT service,
so Windows binds no driver and neither of those backends can ever see them.

Pairing defaults **off**. The LTK handshake writes the host address into
controller flash, which has only two slots and can evict a console's entry; the
UI turns it on explicitly via `set_pairing_enabled`.

⚠️ The published gyro is derived from a fused angle field, not a measured rate —
see [BLUETOOTH_TRANSPORTS.md](./BLUETOOTH_TRANSPORTS.md) for what is and is not
reachable on this hardware.

#### 5. Bluetooth Classic Backend (`classic_bt.rs`)

**BR/EDR gamepads (Switch Pro) on a WinUSB-bound dongle.** Device IDs are
`btc:switch_pro:{address}`.

Not feature-gated. Enumerates nothing until a controller **with a stored link
key** connects, so on a machine that has never run the `bt_classic` pairing tool
it costs one idle thread and touches no radio at all. Shares the dongle with the
Joy-Con 2 backend rather than competing for it.

Reads the controller's own stick calibration out of SPI flash; without it the
sticks trace a square rather than a circle.

#### 6. Steam Controller (2026, "Triton") Backend (`steam_controller.rs`)

**The Valve pad read straight off its HID reports, not through SDL.** Device id stays
SDL's `sdl:generic:{USB serial}`, so a patch and calibration saved under SDL carry
over. SDL is told to leave the pad alone in `sdl_backend::try_init`: its driver turns
the pad's lizard mode off every 3 s from inside the update that reads every SDL pad,
with a feature report that waits on the pad **with no timeout** — a puck can hold one
for seconds, and the whole pad froze for as long.

- **Identity is a USB-id range, hardcoded:** `steam_haptics::is_steam_controller` =
  `0x28DE:0x1302..=0x1305` (the pad, and the dongles). The same range decides the
  capacitive/grip pin naming (`automap::capacitive_misc_mask`) and the square-pad
  glyphs, and `steam_controller::PUCKS = [0x1304, 0x1305]` names the wireless
  dongles (Proteus, Nereid), whose pad slots are the vendor collections on interfaces
  **2..5** (`is_slot`).
- ⚠️ **A new pad or dongle PID has to be added to all three.** A PID outside
  `1302..=1305` is no Steam Controller to any of them: it falls to the SDL path, whose
  driver is the one that stalls the pad, and hiding it takes one node (see the
  pitfall below). A PID inside the range but not in `PUCKS` is read as a **wired**
  pad: every vendor collection it has becomes a pad slot, a dongle's own interface
  included, and an empty slot answers nothing, so its reader and keeper open it over
  and over. When a user reports a pad that will not stay up, read the hardware ids out
  of a device-list dump before touching the reader.
- **Per slot, two threads:** a reader that only reads, and a keeper that sends lizard
  mode off every 3 s and the IMU setting when its timestamps stall (Steam Input
  resets the IMU as it takes the pad). A slot with no pad on it is opened again every
  5 s — a handle opened before HidHide cloaked the dongle sees a pad never arrive.
- **A handle that stops delivering is opened again:** 2 s of silence on a reporting
  pad reopens it (a handle HidHide cloaks while it is open reads nothing, with no
  error, from then on), and 2 s more on the fresh handle means the pad is gone. A
  handle that *dies* — its node disabled, which is what FlexInput's software replug
  does — is chased for `GONE_RETRY` (1.5 s) before the slot is given up on, so a pad
  FlexInput has just hidden comes back on its own.
- Haptics, the lizard-mode and IMU settings, and the pad's link reports live in
  `steam_haptics.rs`, over a handle of its own. The backend's `poll` only takes what
  the slot threads have already read, so the I/O loop never waits on a puck; it is
  SDL's backend that runs on `own_thread.rs` for that reason, and the SC2 keeps SDL's
  id form so its pads look the same to a saved patch.

**HidHide interaction.** A Steam Controller is the one pad FlexInput hides as a *set*
of nodes — `instance_ids_to_hide` takes every vendor collection of every interface
(a puck has one per pad slot, plus its own) and leaves the Mouse/Keyboard collections
of lizard mode alone. See the pitfall below and
[UI_ARCHITECTURE.md](./UI_ARCHITECTURE.md)'s HidHide section.

---

## Device Layouts (`layouts.rs`)

### Canonical Pin Definitions

Each controller family exposes a standardized set of pins via `standard_outputs()`:

```rust
pub fn standard_outputs(kind: &ControllerKind) -> Vec<SourcePin> {
    match kind {
        ControllerKind::XInput => vec![
            SourcePin { id: "left_stick",    type: SignalType::Vec2 },
            SourcePin { id: "right_stick",   type: SignalType::Vec2 },
            SourcePin { id: "dpad",          type: SignalType::Vec2 },
            SourcePin { id: "left_trigger",  type: SignalType::Float },
            SourcePin { id: "right_trigger", type: SignalType::Float },
            SourcePin { id: "btn_south",     type: SignalType::Bool },
            // ... all standard buttons
        ],
        ControllerKind::DS4 => vec![
            // DS4-specific pins (touchpad, lightbar feedback)
        ],
        // ... etc
    }
}
```

### Haptic Input Pins

Devices that accept feedback signals expose haptic inputs:

```rust
pub fn haptic_inputs(kind: &ControllerKind) -> Vec<FeedbackInlet> {
    match kind {
        ControllerKind::XInput => vec![
            FeedbackInlet { id: "rumble_strong", type: SignalType::Float },
            FeedbackInlet { id: "rumble_weak",   type: SignalType::Float },
        ],
        ControllerKind::DualSense => vec![
            FeedbackInlet { id: "rumble_strong",  type: SignalType::Float },
            FeedbackInlet { id: "rumble_weak",    type: SignalType::Float },
            FeedbackInlet { id: "hd_l_amp",       type: SignalType::Float },
            FeedbackInlet { id: "hd_r_amp",       type: SignalType::Float },
            FeedbackInlet { id: "trigger_l_mode", type: SignalType::Float },
            // ... adaptive trigger controls
        ],
    }
}
```

---

## Virtual Devices (`crates/virtual`)

### VirtualDevice Trait

```rust
// crates/virtual/src/lib.rs
pub trait VirtualDevice: Send {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn sink_pins(&self) -> &'static [SinkPin];      // ordered input pin layout
    fn send(&mut self, pin: &str, value: Signal);   // ONE pin at a time…
    fn flush(&mut self);                            // …then commit (submit HID report)
    fn reset_outputs(&mut self) {}                  // zero + flush (bypass)
    fn is_connected(&self) -> bool { true }
    fn output_pins(&self) -> &'static [FeedbackOutlet] { &[] }  // feedback back into graph
    // …persistence is handled by the HIDMaestro helper, not a trait method…
}
```

> There is no `DeviceKind { XInput, DS4, DualSense, KeyMouse }` enum on the trait, and
> `send` does NOT take a whole `HashMap` — the I/O thread calls `send(pin, value)` per
> pin, then `flush()`. Device kind is a `ControllerKind` (above) / the device id prefix,
> not a separate virtual enum.

### Virtual Device Implementations

#### XInput Virtual Pad (`hidmaestro_device.rs`)

Emulates Xbox 360 controller via HIDMaestro:
- Creates virtual XUSB device node
- Maps signals to XInput report structure
- Supports rumble feedback (strong/weak motors)

**Signal Mapping:** each `send(pin, value)` writes one field of an internal report
struct (stick axes → i16, triggers → u8, buttons → bit flags, rumble → motor bytes);
`flush()` then submits the assembled HID report to the driver. Conceptually:

```rust
fn send(&mut self, pin: &str, value: Signal) {
    match pin {
        "left_stick_x"  => self.report.left_x  = to_i16(value),
        "left_trigger"  => self.report.lt      = to_u8(value),
        "btn_south"     => self.report.set_button(BTN_A, value.as_bool()),
        // …rumble_strong/weak come back via output_pins()…
        _ => {}
    }
}
fn flush(&mut self) { self.device.send_report(&self.report); }
```

#### DualShock 4 / DualSense Virtual Pads

Similar to XInput but with DS-specific report structures:
- Touchpad coordinates
- Light bar RGB control
- HD rumble (DualSense)
- Adaptive trigger resistance (DualSense)

The **DualSense Edge** (`virtual.hm.dualsense_edge`, PID 0x0DF2) is the
DualSense plus its two back buttons and two Fn buttons. They sit in the
descriptor's vendor-defined bits of report byte 10 (0x10 left Fn, 0x20 right
Fn, 0x40 left back, 0x80 right back), so the profile's `extendedReport`
places them (`ExtendedLayout::extra_buttons`), not `buttonMap`. Pins:
`btn_paddle_l1`/`r1` = back buttons, `btn_paddle_l2`/`r2` = Fn — SDL's paddle
order, so an Elite pad's paddles carry over. A physical Edge publishes the same
pins.

#### USB audio composites (`composite_device.rs`, `crates/usbip`)

A real USB DualSense is four interfaces: USB Audio Class speaker/haptics out
(4 ch, 48 kHz; channels 3/4 drive the actuators), microphone in, and HID. The
UMDF driver can present only the HID one, so a pad's **Audio & Haptics**
option swaps its node to the composite kind (`virtual.usb.dualsense[_edge]`,
see `USB_AUDIO_VARIANTS`): the whole device, served by an in-process USB/IP
server (a port of HIDMaestro's usbip backend) and attached through usbip-win2's
signed virtual host controller, which the helper installs from the copy bundled
in the exe on first use. Windows binds its own usbaudio.sys and hidusb, so a
game streams its authored haptic waveform to it like to a wired pad.

- The HID side is the plain profile's encoder and output decode
  (`sony_feedback.rs`); only the transport differs.
- The game's haptic channels are measured (`flexinput_core::haptic_pcm`) into
  `hd_l/r_amp` + `hd_l/r_freq` source pins, which Auto-Map routes to a physical
  pad's HD rumble (Switch Pro, USB DualSense).
- FlexInput tells its own composites from real pads by the USB serial it gives
  them ("FX" + 12 hex, `flexinput_usbip::serial_for`): `devnode.rs` walks a HID
  interface up to its USB device; SDL reads the serial directly.
- The device lives in this process, so it can't persist past it.

#### Virtual Keyboard/Mouse (`keymouse_hm.rs`)

Emulates KB/M via HIDMaestro:
- Maps AutoMap pins to keycodes/mouse deltas
- Supports scroll wheel
- Configurable mouse sensitivity multiplier

**Pin Mapping:**
```rust
const KEYMOUSE_DEFAULT_PINS: &[&str] = &[
    "key_escape", "key_shift", "key_ctrl", "key_alt", "key_win",
    "mouse_left", "mouse_right", "mouse_middle",
    "mouse_back", "mouse_forward",
    "scroll_up", "scroll_down", "scroll_left", "scroll_right",
    "scroll_y", "scroll_x",  // Analog scroll rate
    "mouse", "mouse_x", "mouse_y",  // Mouse delta
    "mouse_move", "mouse_move_x", "mouse_move_y",  // Absolute move
];
```

---

## HIDMaestro Integration (`crates/hidmaestro`)

### Architecture

HIDMaestro is a pure-Rust UMDF2 (User-Mode Driver Framework 2) client that creates virtual HID devices without requiring ViGEmBus installation.

**Components:**
1. **Helper binary** - Elevated process that installs drivers and manages device lifecycle
2. **Main app** - Communicates with helper via named pipes / shared memory
3. **Device nodes** - Virtual HID devices created in helper, exposed to OS

### Helper Communication (`helper_ipc.rs`)

The real IPC enum is `Request` (with a matching `Response`) in
`crates/hidmaestro/src/helper_ipc.rs` — there is no `HelperMessage`/`DeviceKind`; the
device kind is carried inside `profile_json`, and the helper allocates the controller
index itself:

```rust
pub enum Request {
    Hello { parent_pid: u32, persist: bool },   // first msg: watch parent, set persistence
    Ping,
    EnsureDriver,                               // install driver if missing (idempotent)
    ReinstallDriver,                            // clean reinstall
    UninstallDriver,
    Create { device_id: String, profile_json: String, index_hint: u32, /* +poll_interval_ms */ },
    Destroy { instance_id: String },
    ListDevices,                                // reclaim-on-startup enumeration
    HidHideApply { /* whitelist, blacklist, active */ },
    // …
}
```

### Device Creation Flow

1. **App** calls `helper::create_device(kind, id)`
2. **Helper** loads UMDF2 driver DLL
3. **Driver** creates virtual HID device node in OS
4. **Helper** returns success/failure to app
5. **App** can now send signals to the virtual device

### Persistence Mode

When `persist_virtual_devices` is enabled:
- Helper keeps devices alive after app exits
- Devices are reclaimed on next app launch
- Prevents "orphaned" virtual controllers

**Implementation:**
```rust
// In helper.rs
pub fn set_persist(persist: bool) {
    // Send message to helper process via IPC
    // Helper updates its persistence flag and adjusts cleanup behavior
}
```

### Rumble Feedback Shaping

Virtual pads apply perceptual shaping to rumble signals before sending to hardware:

```rust
fn shape_rumble(signal: Signal, floor: f32, max: f32, exp: f32) -> Signal {
    let value = signal.as_float();
    if value < floor {
        Signal::Float(0.0)  // Below threshold, silent
    } else {
        // Remap from [floor, 1.0] to [0, max] with power curve
        let remapped = ((value - floor) / (1.0 - floor)).powf(exp) * max;
        Signal::Float(remapped.clamp(0.0, max))
    }
}
```

Only classic rumble (`rumble_strong`/`rumble_weak`) landing on HD amplitude
pins is shaped; an `hd_*` amplitude a USB audio composite measured from the
game's haptic waveform passes through as authored.

**Why shape?**
- Classic rumble signals are often weak (0.1-0.3)
- HD voice-coil actuators have perceptual thresholds
- Shaping ensures faint game rumble is still felt on Switch Pro / DualSense

---

## Device Calibration (`calibration.rs`)

### Analog Stick Deadzone Calibration

Users can calibrate deadzones per device:

```rust
pub struct CalibrationData {
    pub center_x: f32,     // Resting X position
    pub center_y: f32,     // Resting Y position
    pub deadzone_radius: f32,  // Minimum deflection to register
}
```

**Calibration Window:**
- Shows live stick position as dot on 2D plane
- User moves stick through full range
- App computes center and deadzone from sampled data
- Stores in `AppSettings::device_calibrations` map

### Gyroscope Multiplier

Per-device gyro sensitivity scaling:
```rust
pub struct GyroCalibration {
    pub multiplier: f32,     // 0.5 to 2.0 (1.0 = native)
    pub offset_x: f32,       // Bias subtraction
    pub offset_y: f32,
    pub offset_z: f32,
}
```

Applied in `preprocess_dev_sigs()` before graph evaluation.

---

## Device Polling Thread (`spawn_io_thread`)

### Responsibilities

1. **Poll physical devices** at `polling_hz`
2. **Collect MIDI input** if MIDI backend active
3. **Send virtual device outputs** from processing thread results
4. **Manage device lifecycle** (create/destroy via worker)

### Thread Structure

```rust
pub fn spawn_io_thread(
    backends: Vec<Box<dyn DeviceBackend>>,
    midi_backend: Arc<Mutex<Option<MidiBackend>>>,
    proc_device_signals: ArcSignals,  // Write to UI
    sink_bus: SinkBus,               // Read from processing
    shared_virtual_devices: SharedDevicePool,
    active_tab_device_ids: Arc<RwLock<HashSet<String>>>,
    io_bypass: Arc<AtomicBool>,
    ui_nav_suppress: Arc<AtomicBool>,
    // ... more params
) {
    std::thread::spawn(move || {
        loop {
            let start = Instant::now();
            
            // 1. Poll physical devices
            for backend in &mut backends {
                let devices = backend.poll();
                for dev in devices {
                    for (pin_id, signal) in dev.signals {
                        proc_device_signals.write(|map| {
                            map.insert((dev.id.clone(), pin_id), signal);
                        });
                    }
                }
            }
            
            // 2. Send virtual device outputs
            if !*io_bypass.load() && !*ui_nav_suppress.load() {
                for dev in shared_virtual_devices.lock().unwrap().iter_mut() {
                    if active_tab_device_ids.read().unwrap().contains(dev.id()) {
                        let signals = sink_bus.read().unwrap()
                            .get(&(dev.id().to_string(), "*"))
                            .cloned()
                            .unwrap_or_default();
                        dev.send(&signals);
                    } else {
                        dev.reset_outputs();
                    }
                }
            }
            
            // 3. Sleep until next tick
            let elapsed = start.elapsed();
            let period = std::time::Duration::from_secs_f64(1.0 / polling_hz as f64);
            if elapsed < period {
                thread::sleep(period - elapsed);
            }
        }
    });
}
```

### Bypass Modes

**Manual bypass:** User toggles tab bypass button → `io_bypass = true`
- All virtual devices receive `reset_outputs()` (zero signals)
- Physical devices still polled (for display purposes)

**Auto-bypass:** Tab bound to process not in foreground → `auto_bypass = true`
- Same as manual bypass but triggered by foreground detection

**Panic mode:** Global shortcut engaged → `panic_active = true`
- Forces bypass on active tab only
- Other tabs unaffected

**UI navigation suppress:** Gamepad driving FlexInput UI → `ui_nav_suppress = true`
- Mapped output silenced so game doesn't receive nav inputs
- Raw input still published for live graph updates

---

## Device Rate Monitoring (`device_rates`)

Per-device measured polling rates displayed in canvas:

```rust
pub struct DeviceRates {
    rates: HashMap<String, u32>,  // device_id → actual Hz
}
```

**Measurement method:**
- I/O thread timestamps each poll iteration
- UI reads rates every few seconds (not every frame)
- Smoothed with exponential moving average to avoid flicker

Used by `device_rates` parameter in canvas viewer to show live feedback.

---

## Ping Request System

Users can "ping" a physical device to verify it's the correct one:

```rust
pub struct PingRequests {
    pending: Vec<String>,  // Device IDs to ping
}

// In I/O thread:
for dev_id in ping_requests.lock().unwrap().drain(..) {
    if let Some(dev) = shared_virtual_devices.lock().unwrap()
        .iter_mut()
        .find(|d| d.id() == dev_id) 
    {
        // Send 200ms rumble pulse
        dev.send_rumble_pulse(0.5, 200);
    }
}
```

Triggered by clicking device icon in virtual devices panel.

---

## Spike Filter Settings

Per-device analog signal filtering to remove noise spikes:

```rust
pub struct SpikeFilterSettings {
    enabled: bool,
    sensitivity: f32,  // 0..100 (higher = more aggressive)
}
```

Applied in I/O thread after polling, before signals reach processing thread.

**Algorithm:**
- Compare current sample to previous sample
- If delta exceeds threshold (based on sensitivity), replace with previous value
- Smooths jittery analog sticks without affecting legitimate fast movements

---

## Key Files Summary

| File | Purpose | Lines |
|------|---------|-------|
| `crates/devices/src/lib.rs` | Backend trait, initialization | ~100 |
| `crates/devices/src/gilrs_backend.rs` | gilrs gamepad polling | ~400 |
| `crates/devices/src/sdl_backend.rs` | SDL3 motion sensor access | ~300 |
| `crates/devices/src/midi/` | MIDI ports, codec, loop guard | ~2000 |
| `crates/core/src/midi.rs` | MIDI pin grammar, shared by every crate | ~720 |
| `crates/devices/src/layouts.rs` | Pin definitions per controller kind | ~500 |
| `crates/devices/src/steam_controller.rs` | Steam Controller (2026) raw-HID reader, per-slot threads | ~1200 |
| `crates/devices/src/steam_haptics.rs` | Its grip/trackpad motors, lizard mode, IMU setting | ~1700 |
| `crates/devices/src/own_thread.rs` | A backend that can block, on a thread of its own | ~350 |
| `crates/devices/src/hidhide.rs` | HidHide client wrapper, instance ids to mask per pad | ~740 |
| `crates/devices/src/linux_hide.rs` | The same masking on Linux (pkexec, private nodes) | ~990 |
| `crates/hidmaestro/src/server.rs` | Elevated apply: masking, first-hide replug, teardown | ~1600 |
| `crates/ui/src/app/settings_window.rs` | The HidHide reconcile: what to hide, and for how long | ~2700 |
| `crates/devices/src/joycon2_backend.rs` | Joy-Con 2 backend surface | ~660 |
| `crates/devices/src/classic_bt.rs` | BT Classic transport and pad state | ~1500 |
| `crates/btle/src/lib.rs` | HCI host stack over a WinUSB dongle | ~2700 |
| `crates/btle/src/radio.rs` | Shared-radio arbitration for both transports | ~660 |
| `crates/joycon2/src/reports.rs` | Switch 2 report parsing and orientation | ~4500 |
| `crates/joycon2/src/dongle.rs` | Switch 2 BLE transport | ~2830 |
| `crates/virtual/src/lib.rs` | VirtualDevice trait | ~50 |
| `crates/virtual/src/hidmaestro_device.rs` | XInput/DS4/DualSense impls | ~600 |
| `crates/virtual/src/keymouse_hm.rs` | Keyboard/mouse emulation | ~300 |
| `crates/virtual/src/layouts.rs` | Virtual device pin layouts | ~200 |
| `crates/hidmaestro/src/lib.rs` | HIDMaestro driver client | ~100 |
| `crates/hidmaestro/src/helper_ipc.rs` | Helper process communication | ~200 |
| `crates/hidmaestro/src/deploy.rs` | Driver installation logic | ~300 |

---

## Common Pitfalls & Gotchas

### 1. Device ID Format Consistency

Device IDs must match exactly across all systems:
- I/O thread writes to `proc_device_signals` using `{backend}:{family}:{instance}`
- Processing graph reads from same format in `dev_sigs`
- Virtual devices use `virtual.{kind}.{id}` format

**Mismatch symptom:** Signals appear in I/O but not in processing (or vice versa)

### 2. Thread Safety for Shared State

`Arc<RwLock<T>>` and `Arc<Mutex<T>>` are used extensively:
- **RwLock** for read-heavy data (device lists, settings)
- **Mutex** for write-heavy or complex invariants (virtual device pool)

**Never hold locks across await points or long computations.**

### 3. Polling Rate vs Sample Rate

- **Polling rate** (I/O thread): How often devices are read (500-4000 Hz)
- **Sample rate** (Processing thread): How often graph is evaluated (500-2000 Hz)

If polling > sample rate, multiple polls accumulate between evaluations. The engine handles this via catchup ticks.

### 4. Virtual Device Lifecycle

Devices persist across tab switches but NOT across app restarts (unless `persist_virtual_devices` enabled). Always check `is_connected()` before sending signals.

### 5. HIDMaestro Helper Elevation

Helper binary must run elevated (Administrator) to install UMDF2 drivers. The app self-re-execs with elevation on first launch or when driver is missing.

**User-facing symptom:** "HIDMaestro driver not installed" error in settings.

### 6. Rumble Feedback Direction

Feedback signals flow **backward** along AutoMap wires:
- Virtual pad rumble → physical pad haptic inputs
- Network receive → local pad haptics
- ASTH output → physical pad HD rumble

This is handled automatically by `resolve_feedback_pin()` in automap.rs.

### 7. Changing a virtual device's HID report descriptor requires a PID bump

The HIDMaestro helper reclaims persisted virtual devices by `device_id` and never
re-applies the report descriptor to an existing node. If you change a virtual device's
HID report descriptor (e.g. widen a mouse report to add a scroll field), you MUST also
bump that profile's PID — otherwise the stale-node guard keeps the OLD device and the
driver desyncs from the new report layout (this once broke LMB/RMB after a mouse report
change). Bumping the PID forces destroy+recreate. See DEVELOPMENT_GUIDELINES.md →
*"HIDMaestro … requires a PID bump"*.

### 8. Hiding a Steam Controller replugs it, and the replug can loop

Hiding a Steam Controller is a **set** of nodes (`instance_ids_to_hide` →
`steam_controller_hides_node`): every vendor collection of every interface on the
puck — one per pad slot, plus the puck's own — and FlexInput's own reader is opened
on one of them. The first hide of a pad is followed by a software replug of each of
those nodes (`replug_devnode`: disable, re-enable), so a program that already had the
pad open — Steam opens a puck the moment it can see it — lets go of it. That is why a
pad on a puck disappears once, right after it is hidden, and comes back for good.

The loop it can fall into, and the three guards:

1. The replug takes the pad out of enumeration for a second or more (disable,
   re-enable, re-bind, and FlexInput's reader re-finds the slot on its 2 s poll).
2. The app rebuilds its targets from the pads it can see, so in that gap the target
   set is empty and the apply **drops our entries from the blacklist**: the pad is
   open to Steam again.
3. The pad's return is then a hide of a *visible* device, which is "the first time",
   which replugs it again — appear, disappear, appear, for as long as FlexInput runs.
   Only showing the pad by hand (the eye button on its card) stops it, which is how
   the reports read.

| Guard | Where |
|---|---|
| The mask rides out a gap of a few seconds, so the pad's return is no apply at all | `settings_window::HIDHIDE_BLIP_GRACE` (+ `hidhide_sticky` for longer gaps) |
| The replug is owed once per **hide**, not once per apply: ids this helper already cycled are not cycled again | `server::HidHideApplied::cycled`, `ids_to_replug` |
| The slot survives its handle dying (1.5 s of reopens) instead of ending, so the pad is out of the list for less time | `steam_controller::GONE_RETRY` |
| The cycle is checked and escalates: re-enable → re-scan the nearest ancestor → cycle the interface node above the collection → remove the node's subtree and re-enumerate its parent, each rung traced with what Windows answered | `orchestrator::replug_devnode`, `CycleReport`, `revive_into`, `rescan_into`, `interface_node_above` |
| …and it is run ONLY on the Steam Controller's ids, because on anything else it takes the pad away for good; every other freshly masked pad is reported as `hand_replug` and the user is asked to re-connect it | `server::cycle_reaches_this_pad`, `server::ids_to_replug`, `server::ids_needing_a_hand_replug`, `settings_window::hand_replug_notice_text` |
| One pad is cycled at most once per FlexInput session: the record survives the pad leaving the target set, so de-selecting and re-selecting does not take it away again | `server::cycled_record`, `HidHideApplied::cycled` |
| The connect-time gyro measurement waits out the cycle instead of starting on a pad that is on its way out: the prompt's first stage is "Taking exclusive control", and it is the app — seeing the pad back in the list — that ends it | `settings_window::TakeoverWatch`, `note_takeover`, `takeover_stage`, `warmup_overlay::Takeover`, `Match::waiting` |
| That ladder is retried on later applies and at teardown for ids FlexInput cycled, finding the node even when Windows left it a *phantom* (out of the tree, still remembered) | `orchestrator::devnode_needs_help`, `revive_devnode`, `locate_devnode(…, true)` |
| No cycle at all unless HidHide took FlexInput's whitelist entry, so a hide cannot cut the app off from the pad it hid | `server::handle_hidhide_apply` (`whitelisted`) |
| The app, not the helper, decides whether the pad came back (the helper cannot see what is being read), and says so: a stuck node or a pad still missing 8 s on gets a 3-second notice asking for a physical replug | `settings_window::poll_hidhide_replug`, `poll_hidhide_cycled`, `chrome::draw_notices` |

Only `HID\…` nodes are ever cycled: HidHide masks those, and a `USB\…` composite
parent takes every interface under it down with it. A **wired** Sony pad would be
cycled by that rule on its own: measured on two of them, its node is
`HID\VID_054C&PID_0CE6&MI_03\8&…` and `HID\VID_054C&PID_0DF2&MI_03\4&…` — with no
`&ColNN`, because that interface describes one top-level collection, so the
collection's PDO *is* the interface's HID child. It is not cycled, because the cycle
does not survive contact with a wired composite's child. The measurement, on the
owner's own pad, two runs in a row:

```
[helper] hidhide: replugged newly hidden HID\VID_054C&PID_0CE6&MI_03\8&E0337B5&0&0000:
         back up after re-enabled — disable -> CR_SUCCESS | enable -> CR_SUCCESS
[helper] hidhide apply: active=true hidden=2 (was_active=true, replugged=1, stuck=0) whitelist=true
```

Windows considers that cycle a complete success: the node is present, `DN_STARTED`,
problem code 0, and every rung of the ladder below the first was never even reached.
The pad is nevertheless gone from FlexInput's list for good, and only a physical
re-plug brings it back — so no rung, phantom lookup or subtree removal, is going to
fix it, and the honest answer is the notice that says so. The instance id itself is not
the problem either: `8&E0337B5` was stable across sessions and across physical
re-plugs. Why the pad's HID face does not come back to be read behind a node Windows
insists is running is still unexplained; the `hand_replug` path exists because it has
to be, not because it was understood.

The escalation ladder stays for the Steam Controller, whose nodes it has always brought
back. Whether a wired pad's face can be re-published at all without hands on the cable
is an open question; §9 covers the other thing tried for this problem (an exclusive
HID open instead of a mask).

⚠️ The set of nodes is decided by the hardcoded `0x28DE:0x1302..=0x1305` range, so a
new dongle PID outside it hides ONE node — as likely as not an empty pad slot — leaves
the pad open to Steam, and gets the pad grabbed and dropped repeatedly. Check the USB
ids of a report before reading the reader. See *Steam Controller (2026) Backend* above.

### 9. Masking cannot be replaced by opening the pad exclusively

Ran this to the ground on real hardware rather than reasoning about it
(`crates/devices/src/bin/hid_exclusive_probe.rs`). The claim being tested was that
Windows already has exclusive locks on HID reports and only hidapi fails to ask for
one. **The mechanism is real:** `CreateFileW(…, dwShareMode = 0, …)` on a HID
top-level collection's PDO is accepted when nobody holds it, and every later open of
that same collection then fails with `ERROR_SHARING_VIOLATION` (32) — shared,
read-only, or another exclusive, from another process as much as from the same one.
And hidapi is indeed the part that does not support it: `windows/hid.c`'s
`open_device` hardcodes `FILE_SHARE_READ|FILE_SHARE_WRITE`, and its enumeration
opens every interface it is listing and `continue`s past any it cannot open — so a
locked collection also disappears from other programs' device *lists* (measured: a
second process's hidapi enumeration lost the locked `…&Col04` and kept its five
siblings). That masking is only as wide as hidapi, though: at the PnP level the node
is untouched — `Get-PnpDevice` still reports the locked `HID\…&COL04` as `OK` — so an
enumerator that asks SetupAPI instead of opening each interface (DirectInput, raw
input) still sees the pad, and sees one it cannot open.

It still cannot replace HidHide, for two reasons:

- **The first opener decides.** Share bits are recorded at open time, so anyone who
  already holds the pad shared makes FlexInput's exclusive open fail with 32 — measured
  exactly that way on the wired Sony pad here, with FlexInput (its own hidapi handles)
  and Steam running. Getting a pad back from a handle that is already open needs the
  devnode replug (the thing that loses wired pads, §8) or a filter driver, so an
  exclusive lock only covers the case where FlexInput wins that race.
- **The lock locks FlexInput out too.** A pad FlexInput reads has more than one open
  on it already: `gyro.rs` holds a hidapi handle for motion, and the haptics paths
  open it again. Those are certainly refused a lock — measured in step [3] of the
  probe, in the same process as well as another — and hidapi's own enumeration drops
  the locked collection from the list (step [5]), so the app would lose the pad from
  its own view of it. Single-owner HID — one exclusive handle serving input, motion
  and haptics — would have to exist first. Whether `Windows.Gaming.Input`
  (what `gilrs` reads a Sony pad through) opens the PDO at all, and so is refused too,
  was NOT settled: the pad on this bench is always held by FlexInput and Steam first,
  so step [4] only reports that the target is not a free gamepad.

So at best an exclusive open is a *best-effort extra* (no driver, no elevation, and it
really does mask from hidapi/SDL consumers), never a substitute: it cannot hide the
XUSB/XInput face, it is only a mask to the extent a consumer enumerates by opening
(SetupAPI still reports a locked node `OK`), and it adds a failure mode HidHide does
not have — any other program that manages to lock a pad first takes it away from
FlexInput entirely, with no IOCTL to undo what it did.

Run it with the pad free, or it measures the race instead of the mechanism:

```
cargo run -p flexinput-devices --bin hid_exclusive_probe -- 054C:0DF2   # VID:PID, VID:PID#n or VID:PID@Col04
cargo run -p flexinput-devices --bin hid_exclusive_probe -- --all       # what hidapi will list, unfiltered
cargo run -p flexinput-devices --bin hid_exclusive_probe -- 0457:0819@Col04 --hold 12  # sit on one PDO for a second process
```

---

## References

- Device trait: `crates/devices/src/lib.rs`
- Steam Controller reader and haptics: `crates/devices/src/steam_controller.rs`, `steam_haptics.rs`
- HidHide client and instance-id resolution: `crates/devices/src/hidhide.rs`
- Elevated apply (masking, first-hide replug, teardown): `crates/hidmaestro/src/server.rs`
- Virtual device trait: `crates/virtual/src/lib.rs`
- HIDMaestro client: `crates/hidmaestro/src/lib.rs`
- Layout definitions: `crates/devices/src/layouts.rs`, `crates/virtual/src/layouts.rs`
- I/O thread spawn: `crates/ui/src/app/threads.rs`
