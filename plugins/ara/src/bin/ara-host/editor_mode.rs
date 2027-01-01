//! The `editor` mode of the test host (M1b2): the host analyses the files in an ARA document,
//! binds a plugin instance to it, opens the plugin's editor in a real AppKit window (the
//! CLAP GUI extension, cocoa, child of the content view) and runs one phase of the check. A
//! phase ends when the page's report arrives in the plugin's report file (DS_ARA_OUT). The
//! main thread pumps the run loop in slices: the page's timers, the compositor, the main
//! dispatch queue (the plugin answers the web view there) and the event delivery need it.
//!
//! ```text
//! ara-host <bundle> editor --files <wav>... --editor-mode ready|keys|focus|resize|measure|edit|shell|analyse|net|transport|hit|menu|geometry
//!                          |edit-round|open-first|refuse|bigpost
//!                          [--cycles N] [--archive <file>] [--arg <text>] [--no-ara]
//!                          [--late-files <wav>...] [--wait-sync]
//!                          [--restore-archive <file>]
//! `--restore-archive <file>` (#568): the host holds the archive and restores it into the
//! document (after the sources are added, before the editor opens) — the copies of the document
//! data are set and the apply of the worker races the page of the editor.
//! `--restore-first` (#767, with `--restore-archive`): the sources are added with no request and the archive is restored at once, as a
//! DAW opens a saved project: no analysis ran in this process, so what the page shows comes from the archive alone.
//! `--read-after-restore` (#771, with `--restore-first`): the host then enables the samples access of the restored sources (no request).
//! Mode `candidates-window` (#806, with `--restore-archive --restore-first --read-after-restore --store-in-window <file>`): the page sends a write
//! of the project (row heights, no hit changes) every 100 ms; the host stores the archive at the first row `window_page_cmd` of the plugin,
//! a command that went through `changed_after` while the window of the candidates rebuild was open. The page reports `cw-end`.
//! `--store-at-edit <file>`: the archive is stored the moment the page's edit report arrives
//! (modes `edit`, `edit-destroy`, `edit-region`); `edit-destroy` then closes the editor and the
//! document at once. `edit-region`: after the edit the host trims the region of the edited
//! source (`--region a,d,p`). `analyse-race --destroy-late <i> --archive-window <file>`: the
//! host destroys source `i` while the page's own analysis runs and stores an archive in that time.
//! Mode `leftovers` (M1d1): after the page's `leftovers` report the host replaces the audio of source k (`--update-content-after <k>:<wav>`);
//! the page reports again once the plugin has analysed it and told the page.
//! Mode `names` (M1b10): after the page's `names` report the host renames region sequences
//! (`--rename-seq <j>=<name>`), gives them new places (`--reorder-seq <j>=<n>`, #795; `--seq-order <n>...` sets the first places) and moves regions
//! (`--move-region <i>=<j>`); the page reports again.
//! `--late-files` are added to the document (and analysed) while the editor is open: in
//! `open-first` when the page has booted (the files then are `--late-files` only), in
//! `edit-round` and `refuse` after the page's report, in `analyse-race` when the page's own
//! analysis has started. `--wait-sync` (mode `edit`): after the edit the host waits for the row
//! `page_sync` of the plugin's worker (without the scenario `sync-delay`).
//! `--trigger-blind` (#583, #605): the trigger of the late files does not see the page's report until the END of the run
//! has seen it. That is the order of events that a loaded machine gives now and then (the report lands after the trigger was
//! looked at and before the end of the same loop turn), made certain by the event and not by a time (a fixed blind time of
//! 1.5 s could end before the report on a loaded machine, and the fault run then failed for another reason). `--end-on-report`
//! (a fault of the check): the mode `refuse` ends at the report, as it did before #583.
//! ```
//! Keys and clicks are real `NSEvent`s through `[NSApp sendEvent:]` (the S2 finding: the
//! window server path needs the accessibility trust).
use super::*;
use clap_sys::ext::gui::{clap_plugin_gui, clap_window, clap_window_handle};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventType, NSMenu, NSMenuItem, NSResponder, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source_handled: bool) -> i32;
}

type Key = u16;
const K_SPACE: Key = 49;
const K_TAB: Key = 48;
const K_ESCAPE: Key = 53;
const K_RIGHT: Key = 124;
const K_Z: Key = 6;
const FLAG_COMMAND: u64 = 1 << 20;

#[derive(Clone, Copy)]
enum Action {
    Key(Key, u64),
    /// M1b12: a key with a label, its characters, its characters without modifiers, its flags.
    Hk(&'static str, Key, &'static str, &'static str, u64),
    /// A key down and up with `isARepeat` set: a key that is held.
    HkRepeat(&'static str, Key, &'static str, &'static str, u64),
    /// A key, then the host's main thread is blocked for 400 ms before it runs the loop again (a DAW that stalls).
    HkSlow(&'static str, Key, &'static str, &'static str, u64),
    /// A change of the modifier keys alone.
    Flags(&'static str, u64),
    /// A real mouse click (down and up through `[NSApp sendEvent:]`) at a point of the window.
    Mouse(&'static str, f64, f64),
    /// The action of a menu item with no target (Save): what a click on the menu sends.
    Menu(&'static str),
    ClickOut,
    ClickIn,
}

// ---- M1b12 (#561): the record of the keys that reach the host

const FLAG_OPTION: u64 = 1 << 19;
const K_F12: Key = 111;
const K_F13: Key = 105;
const K_F14: Key = 107;

/// One key event that reached the host: through its view (`view`: the next responder of the plugin's view
/// goes on to it) or its main menu (`menu`: a key command of the host, as a DAW has).
struct SeenKey {
    step: String,
    via: &'static str,
    kind: String,
    code: u16,
    chars: String,
    flags: u64,
    title: String,
}

static SEEN_KEYS: Mutex<Vec<SeenKey>> = Mutex::new(Vec::new());
static KEY_STEP: Mutex<String> = Mutex::new(String::new());
/// What the host posted, in order: (label, key code, flags).
/// The class of the window's first responder after a step that may move it: (step, class name).
static FIRST_RESPONDER: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static POSTED_KEYS: Mutex<Vec<(String, u16, u64)>> = Mutex::new(Vec::new());

/// #740 (mode `audition`): the host stands still until the page's first report, then plays from song 0. The process thread
/// keeps what the plugin wrote to its output: every sample while the host stood still, and the first `AUD_PLAY_BLOCKS` blocks
/// of the play. The run compares them with the source audio (`audition_verdict`).
static AUD_PLAY: AtomicBool = AtomicBool::new(false);
static AUD_STOPPED: Mutex<Vec<f32>> = Mutex::new(Vec::new());
static AUD_PLAYING: Mutex<Vec<f32>> = Mutex::new(Vec::new());
const AUD_PLAY_BLOCKS: usize = 400;
const AUD_STOPPED_MAX: usize = 4_000_000;

fn set_step(label: &str) {
    *KEY_STEP.lock().unwrap() = label.to_string();
}

fn see_key(via: &'static str, kind: &str, event: Option<&NSEvent>, title: &str) {
    let (code, chars, flags) = match event {
        Some(e) => {
            let key_like = matches!(e.r#type(), NSEventType::KeyDown | NSEventType::KeyUp);
            (
                if key_like { e.keyCode() } else { 0 },
                if key_like {
                    e.charactersIgnoringModifiers()
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                },
                e.modifierFlags().0 as u64 & 0xffff_0000,
            )
        }
        None => (0, String::new(), 0),
    };
    SEEN_KEYS.lock().unwrap().push(SeenKey {
        step: KEY_STEP.lock().unwrap().clone(),
        via,
        kind: kind.to_string(),
        code,
        chars,
        flags,
        title: title.to_string(),
    });
}

define_class!(
    /// The host's content view, an ANCESTOR of the plugin's view: what a DAW's own view does. It refuses the first
    /// responder (many views of a DAW do), and it takes a key that has no Command as one of its own key commands (a
    /// view above the plugin sees a key equivalent before the plugin's views do).
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AraHostKeyView"]
    struct HostView;

    impl HostView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            false
        }
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> objc2::runtime::Bool {
            let key_like = matches!(event.r#type(), NSEventType::KeyDown);
            if key_like && event.modifierFlags().0 as u64 & FLAG_COMMAND == 0 {
                see_key("view", "equivalent", Some(event), "");
                return objc2::runtime::Bool::YES;
            }
            objc2::runtime::Bool::NO
        }
        /// The editing commands that a host view above the plugin may implement, and that delete or move data: a command that
        /// WebKit derives from a key the page did not use must not reach them while the plugin has the focus.
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            see_key("view", "flagsChanged", Some(event), "");
        }
        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            see_key("view", "keyUp", Some(event), "");
        }
        #[unsafe(method(deleteBackward:))]
        fn delete_backward(&self, _sender: Option<&AnyObject>) {
            see_key("action", "command", None, "deleteBackward:");
        }
        #[unsafe(method(deleteWordBackward:))]
        fn delete_word_backward(&self, _sender: Option<&AnyObject>) {
            see_key("action", "command", None, "deleteWordBackward:");
        }
        #[unsafe(method(moveWordLeft:))]
        fn move_word_left(&self, _sender: Option<&AnyObject>) {
            see_key("action", "command", None, "moveWordLeft:");
        }
        // what WebKit sends to the responder chain for a key it did not use (measured: `noop:`, and `complete:` for Escape)
        #[unsafe(method(noop:))]
        fn noop(&self, _sender: Option<&AnyObject>) {
            see_key("action", "command", None, "noop:");
        }
        #[unsafe(method(complete:))]
        fn complete(&self, _sender: Option<&AnyObject>) {
            see_key("action", "command", None, "complete:");
        }
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            see_key("action", "command", None, "cancelOperation:");
        }
        /// A menu action with no target that reaches this view through the responder chain.
        #[unsafe(method(hostSave:))]
        fn host_save(&self, _sender: Option<&AnyObject>) {
            see_key("menu", "command", None, "Host Save");
        }
    }
);

define_class!(
    /// A view of the host that DOES take the first responder (a text field, a button): the next key view of the plugin's
    /// view, where a Tab would go if the plugin let it.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AraHostFocusView"]
    struct HostFocusView;

    impl HostFocusView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            see_key("focus-view", "keyDown", Some(event), "");
        }
    }
);

define_class!(
    /// The host's window: a key that nobody took ends here when the window itself is the first responder.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "AraHostKeyWindow"]
    struct HostWindow;

    impl HostWindow {
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            see_key("window", "keyDown", Some(event), "");
        }
        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            see_key("window", "keyUp", Some(event), "");
        }
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            see_key("window", "flagsChanged", Some(event), "");
        }
    }
);

define_class!(
    /// The target of the host's key commands (its main menu): every command only records that it ran.
    #[unsafe(super(NSObject))]
    #[name = "AraHostKeyCommands"]
    struct HostCommands;

    impl HostCommands {
        #[unsafe(method(hostKey:))]
        fn host_key(&self, sender: &NSMenuItem) {
            let title = sender.title().to_string();
            // a menu command records its title: the event that made it is not read (the current event of the app may be an older one)
            see_key("menu", "command", None, &title);
        }
    }
);

/// The key commands of the host: the keys of a DAW's own commands (a clip trim, an undo, play) that the
/// plugin's keys must not trigger. Cmd+H and Cmd+Q stand for the system's keys.
const HOST_COMMANDS: [(&str, &str, u64); 11] = [
    ("Host Play", " ", 0),
    ("Host Grid", "g", 0),
    ("Host Audition", "u", 0),
    ("Host Export", "e", FLAG_COMMAND),
    ("Host Y", "y", 0),
    ("Host Cmd J", "j", FLAG_COMMAND),
    ("Host Option X", "x", FLAG_OPTION),
    ("Host Undo", "z", FLAG_COMMAND),
    ("Host Q", "q", 0),
    ("Host Hide", "h", FLAG_COMMAND),
    ("Host Quit", "q", FLAG_COMMAND),
];

fn install_host_commands(app: &NSApplication, mtm: objc2::MainThreadMarker) -> Retained<HostCommands> {
    let target: Retained<HostCommands> = unsafe { msg_send![super(HostCommands::alloc().set_ivars(())), init] };
    let bar = NSMenu::new(mtm);
    let top = NSMenuItem::new(mtm);
    let menu = NSMenu::new(mtm);
    for (title, key, mask) in HOST_COMMANDS {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &objc2_foundation::NSString::from_str(title),
                Some(sel!(hostKey:)),
                &objc2_foundation::NSString::from_str(key),
            )
        };
        item.setKeyEquivalentModifierMask(NSEventModifierFlags(mask as usize));
        unsafe { item.setTarget(Some(&target)) };
        menu.addItem(&item);
    }
    top.setSubmenu(Some(&menu));
    bar.addItem(&top);
    app.setMainMenu(Some(&bar));
    target
}

fn key_record_row() -> String {
    let posted: Vec<serde_json::Value> = POSTED_KEYS
        .lock()
        .unwrap()
        .iter()
        .map(|(l, c, f)| serde_json::json!({"step": l, "code": c, "flags": f}))
        .collect();
    let seen: Vec<serde_json::Value> = SEEN_KEYS
        .lock()
        .unwrap()
        .iter()
        .map(|k| {
            serde_json::json!({"step": k.step, "via": k.via, "kind": k.kind, "code": k.code, "chars": k.chars,
                "flags": k.flags, "title": k.title})
        })
        .collect();
    let responders: Vec<serde_json::Value> = FIRST_RESPONDER
        .lock()
        .unwrap()
        .iter()
        .map(|(l, c)| serde_json::json!({"step": l, "class": c}))
        .collect();
    serde_json::json!({"event": "key_record", "posted": posted, "seen": seen, "first_responder": responders})
        .to_string()
}

/// The steps of the `hostkeys` mode (M1b12), one every `HK_GAP_MS` after the page is ready. Each kind of key of the
/// ticket: a page key, an absent command's key, a key with no command, a key with a modifier, the space bar, the
/// same with a text field of the page in focus, the system keys, and a click out of the plugin and back in.
const HK_GAP_MS: u64 = 900;

fn hostkeys_steps() -> Vec<Action> {
    use Action::*;
    const SHIFT: u64 = 1 << 17;
    const CONTROL: u64 = 1 << 18;
    vec![
        Hk("space", K_SPACE, " ", " ", 0),
        HkRepeat("space-repeat", K_SPACE, " ", " ", 0),
        Hk("page-key", 5, "g", "g", 0),
        Hk("page-add-hit", 4, "h", "h", 0),
        Hk("absent-key", 8, "c", "c", 0), // C = the click: absent in a DAW (U plays a hit on Tab since #740)
        // Export (Cmd+E) is a command of the DAW page since #560; Export Again (Option+Cmd+E) is still absent in host mode
        Hk("absent-key-cmd", 14, "\u{b4}", "e", FLAG_COMMAND | FLAG_OPTION),
        // Q has no command in any preset (Y is the review key since #697)
        Hk("no-command", 12, "q", "q", 0),
        Hk("no-command-shift", 12, "Q", "Q", SHIFT),
        Hk("no-command-cmd", 38, "j", "j", FLAG_COMMAND),
        Hk("no-command-option", 7, "\u{2248}", "x", FLAG_OPTION),
        Hk("page-key-cmd", K_Z, "z", "z", FLAG_COMMAND),
        Hk("escape", K_ESCAPE, "\u{1b}", "\u{1b}", 0),
        Hk("return", 36, "\r", "\r", 0),
        Hk("arrow-left", 123, "\u{f702}", "\u{f702}", 0),
        Hk("function-key", 96, "\u{f708}", "\u{f708}", 0),
        Hk("control-key", 37, "l", "l", CONTROL),
        Hk("cmd-s", 1, "s", "s", FLAG_COMMAND),
        Hk("cmd-w", 13, "w", "w", FLAG_COMMAND),
        HkSlow("slow-delete", 51, "\u{7f}", "\u{7f}", FLAG_OPTION),
        HkSlow("slow-move", 123, "\u{f702}", "\u{f702}", FLAG_OPTION),
        Hk("marker-field-on", K_F13, "\u{f710}", "\u{f710}", 0),
        Hk("field-letter", 8, "c", "c", 0),
        Hk("field-space", K_SPACE, " ", " ", 0),
        Hk("field-cmd-absent", 14, "\u{b4}", "e", FLAG_COMMAND | FLAG_OPTION),
        Hk("field-cmd-none", 38, "j", "j", FLAG_COMMAND),
        Hk("field-option-at", 37, "@", "l", FLAG_OPTION),
        Hk("field-option-lbracket", 23, "[", "5", FLAG_OPTION),
        Hk("field-option-rbracket", 22, "]", "6", FLAG_OPTION),
        Hk("field-delete", 51, "\u{7f}", "\u{7f}", 0),
        Hk("field-undo", K_Z, "z", "z", FLAG_COMMAND),
        Hk("field-tab", K_TAB, "\t", "\t", 0),
        Hk("field-tab-2", K_TAB, "\t", "\t", 0),
        Hk("field-tab-3", K_TAB, "\t", "\t", 0),
        Hk("field-tab-4", K_TAB, "\t", "\t", 0),
        Hk("after-tab", 12, "q", "q", 0),
        Hk("marker-field-off", K_F14, "\u{f711}", "\u{f711}", 0),
        Menu("menu-action"),
        Hk("system-hide", 4, "h", "h", FLAG_COMMAND),
        Hk("system-quit", 12, "q", "q", FLAG_COMMAND),
        Mouse("click-out", 50.0, 300.0),
        Hk("given-back", 12, "q", "q", 0),
        Flags("mod-down", FLAG_COMMAND),
        Mouse("click-in", 560.0, 300.0),
        Flags("mod-up", 0),
        Hk("taken", 12, "q", "q", 0),
        Mouse("click-overlay", 940.0, 540.0),
        Hk("overlay-key", 12, "q", "q", 0),
        Mouse("click-in-again", 560.0, 300.0),
        Hk("marker-end", K_F12, "\u{f70f}", "\u{f70f}", 0),
    ]
}

fn schedule_of(mode: &str) -> Vec<(u64, Action)> {
    match mode {
        "keys" => vec![
            (2500, Action::Key(K_SPACE, 0)),
            (3000, Action::Key(K_RIGHT, 0)),
            (3500, Action::Key(K_Z, FLAG_COMMAND)),
            (4000, Action::Key(K_TAB, 0)),
            (4500, Action::Key(K_ESCAPE, 0)),
        ],
        "focus" => vec![
            (2500, Action::ClickOut),
            (3500, Action::Key(K_SPACE, 0)),
            (4500, Action::ClickIn),
            (5500, Action::Key(K_SPACE, 0)),
        ],
        _ => vec![],
    }
}

fn chars_of(code: Key) -> &'static str {
    match code {
        K_SPACE => " ",
        K_TAB => "\t",
        K_ESCAPE => "\u{1b}",
        K_RIGHT => "\u{f703}",
        _ => "z",
    }
}

fn post_key(code: Key, flags: u64, app: &NSApplication, window: &NSWindow) {
    post_key_chars(code, chars_of(code), chars_of(code), flags, false, app, window);
}

/// A real key down and key up through `[NSApp sendEvent:]` to the window of this host (never a global event).
fn post_key_chars(
    code: Key,
    chars: &str,
    ignoring: &str,
    flags: u64,
    repeat: bool,
    app: &NSApplication,
    window: &NSWindow,
) {
    let chars = objc2_foundation::NSString::from_str(chars);
    let ignoring = objc2_foundation::NSString::from_str(ignoring);
    let none = objc2_foundation::NSString::from_str("");
    let stamp = || objc2_foundation::NSProcessInfo::processInfo().systemUptime();
    // a real keyboard sends a change of the modifier keys before and after a key with a modifier
    let modifier_code: Option<Key> = [(FLAG_COMMAND, 55), (FLAG_OPTION, 58), (1 << 18, 59), (1 << 17, 56)]
        .iter()
        .find(|(f, _)| flags & f != 0)
        .map(|(_, c)| *c);
    let flags_changed = |now: u64| {
        if let Some(c) = modifier_code {
            if let Some(ev) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::FlagsChanged, NSPoint::new(0.0, 0.0), NSEventModifierFlags(now as usize), stamp(), window.windowNumber(), None, &none, &none, false, c,
            ) {
                app.sendEvent(&ev);
            }
        }
    };
    flags_changed(flags);
    for ty in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let ev = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            ty, NSPoint::new(0.0, 0.0), NSEventModifierFlags(flags as usize), objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(), None, &chars, &ignoring, repeat, code,
        );
        if let Some(ev) = ev {
            app.sendEvent(&ev);
        }
    }
    flags_changed(0);
}

fn post_click(app: &NSApplication, window: &NSWindow) {
    let f = window.frame();
    post_click_window(app, window, f.size.width / 2.0, (f.size.height - 28.0) / 2.0);
}

/// A real mouse click at a point of the window (window coordinates), to the window of this host.
fn post_click_window(app: &NSApplication, window: &NSWindow, x: f64, y: f64) {
    let at = NSPoint::new(x, y);
    for (ty, pressure) in [(NSEventType::LeftMouseDown, 1.0), (NSEventType::LeftMouseUp, 0.0)] {
        let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            ty, at, NSEventModifierFlags(0), objc2_foundation::NSProcessInfo::processInfo().systemUptime(), window.windowNumber(), None, 1, 1, pressure,
        );
        if let Some(ev) = ev {
            app.sendEvent(&ev);
        }
    }
}

/// A click of the pointer at a place of the page (CSS pixels from the top left of the web view, which fills the
/// content view): `count` presses and releases, the click count of each one rising, as a user's double click does
/// (M1b11: the finding of a hit made with the pointer in a real web view).
fn post_click_at(app: &NSApplication, window: &NSWindow, x: f64, y: f64, count: isize) {
    // the event number rises with every event: a web view drops an event whose number it has seen
    static EVENT_NO: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(5000);
    let Some(view) = window.contentView() else { return };
    let at = view.convertPoint_toView(NSPoint::new(x, view.bounds().size.height - y), None);
    // the pointer arrives first (a user moves it before the press): a web view takes the first press at a new place as
    // the move that makes it the target
    let moved = |app: &NSApplication| {
        let mv = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::MouseMoved, at, NSEventModifierFlags(0), objc2_foundation::NSProcessInfo::processInfo().systemUptime(), window.windowNumber(), None,
            EVENT_NO.fetch_add(1, Ordering::SeqCst), 0, 0.0,
        );
        if let Some(ev) = mv {
            app.postEvent_atStart(&ev, false);
        }
        pump(app);
    };
    for _ in 0..12 {
        moved(app);
    }
    for n in 1..=count {
        for (ty, pressure) in [(NSEventType::LeftMouseDown, 1.0), (NSEventType::LeftMouseUp, 0.0)] {
            let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                ty, at, NSEventModifierFlags(0), objc2_foundation::NSProcessInfo::processInfo().systemUptime(), window.windowNumber(), None,
                EVENT_NO.fetch_add(1, Ordering::SeqCst), n, pressure,
            );
            if let Some(ev) = ev {
                app.postEvent_atStart(&ev, false);
            }
            pump(app);
        }
    }
    // and the pointer moves on: a web view hands the release to the page with the next event
    for _ in 0..6 {
        moved(app);
    }
}

fn pump(app: &NSApplication) {
    unsafe {
        let mode = objc2_foundation::NSString::from_str("kCFRunLoopDefaultMode");
        CFRunLoopRunInMode(
            (&*mode) as *const objc2_foundation::NSString as *const c_void,
            0.02,
            false,
        );
        let ev = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::KeyDown
                | NSEventMask::KeyUp
                | NSEventMask::FlagsChanged
                | NSEventMask::LeftMouseDown
                | NSEventMask::LeftMouseUp
                | NSEventMask::MouseMoved,
            Some(&NSDate::now()),
            NSDefaultRunLoopMode,
            true,
        );
        if let Some(ev) = ev {
            app.sendEvent(&ev);
        }
        app.updateWindows();
        // #670: a sample point of the focus check: is this host the active app now?
        FOCUS_SAMPLES.fetch_add(1, Ordering::Relaxed);
        if app.isActive() || is_front_app() || FOCUS_FAKE.load(Ordering::Relaxed) {
            FOCUS_ACTIVE.fetch_add(1, Ordering::Relaxed);
        }
        if app.keyWindow().is_some() {
            FOCUS_KEY.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// #670: is this process the active app, as the system sees it? `NSApplication.isActive` alone is blind here: the
/// pump takes no AppKit-defined event, so the app never learns that it became active.
fn is_front_app() -> bool {
    unsafe {
        let me: Option<Retained<AnyObject>> = msg_send![objc2::class!(NSRunningApplication), currentApplication];
        match me {
            Some(me) => msg_send![&*me, isActive],
            None => false,
        }
    }
}

/// #670: the sample points of the focus check (every `pump`): all, with the host as the active app, with a key window.
static FOCUS_SAMPLES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static FOCUS_ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// `--focus-fake-active` (the self-test of the check only): every sample point counts as active, so the whole chain from the
/// host's summary to the FAIL line can be shown on a host where no app can become active (a locked screen).
static FOCUS_FAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FOCUS_KEY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The rows of the plugin's report file (it is rewritten atomically).
fn rows() -> Vec<serde_json::Value> {
    let Some(path) = std::env::var("DS_ARA_OUT").ok().filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// The rows of one event that a test accepts (#583: a job row that lists enough tracks).
fn count_rows_where(event: &str, pred: impl Fn(&serde_json::Value) -> bool) -> usize {
    rows().iter().filter(|r| r["event"] == event && pred(r)).count()
}

fn count_rows(event: &str, kind: Option<&str>) -> usize {
    rows()
        .iter()
        .filter(|r| r["event"] == event && kind.is_none_or(|k| r["kind"] == k))
        .count()
}

fn rss_mb() -> f64 {
    let out = std::process::Command::new("/bin/ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    out.trim().parse::<f64>().unwrap_or(0.0) / 1024.0
}

/// #599: the folder `.prepared` below the cache of the run (the plugin makes it inside the Exports folder of the document), or none.
fn find_prepared(root: &std::path::Path, depth: u32) -> Option<std::path::PathBuf> {
    for e in std::fs::read_dir(root).ok()?.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        if p.file_name().is_some_and(|n| n == ".prepared") {
            return Some(p);
        }
        if depth > 0 {
            if let Some(f) = find_prepared(&p, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

/// #599: (wav files, MIDI files, bytes of the wav files) in the prepared folder, read from the disk as it is now.
fn prepared_counts(dir: &std::path::Path) -> (usize, usize, u64) {
    let (mut wav, mut mid, mut bytes) = (0, 0, 0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".wav") {
            wav += 1;
            bytes += e.metadata().map_or(0, |m| m.len());
        } else if name.ends_with(".mid") {
            mid += 1;
        }
    }
    (wav, mid, bytes)
}

/// #599 round 2: a hash of the names, sizes and modification times of the files of the prepared folder (a rewrite changes it).
fn prepared_sig(dir: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut v: Vec<(String, u64, u128)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let t = m
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos();
            Some((e.file_name().to_string_lossy().into_owned(), m.len(), t))
        })
        .collect();
    v.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn arg_flag(rest: &[String], name: &str) -> bool {
    rest.iter().any(|a| a == name)
}

/// #670: the helper of the busy-user mode. It plays a user who works in another app: its own window is key and the
/// helper is the active app, for as long as the gate runs (a PID that the gate started and ends).
pub fn busy_user(rest: &[String]) -> i32 {
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        eprintln!("busy-user: must run on the main thread");
        return 2;
    };
    let seconds: f64 = args_value(rest, "--seconds")
        .and_then(|v| v.parse().ok())
        .unwrap_or(3600.0);
    unsafe {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        // small, in the lower left corner: it must not cover the test window (120,120 and up)
        let rect = NSRect::new(NSPoint::new(10.0, 10.0), NSSize::new(220.0, 90.0));
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window.setTitle(&objc2_foundation::NSString::from_str("gate: busy user"));
        window.setLevel(4);
        // `--give-back <pid>`: the app in front before the helper (the gate names it). It gets the front back at the
        // end. Else the system has no app in front when the helper ends, and the next test host that starts becomes
        // the app in front without a call of its own.
        let before: Option<Retained<AnyObject>> = match args_value(rest, "--give-back")
            .and_then(|v| v.parse::<i32>().ok())
        {
            Some(pid) => msg_send![objc2::class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid],
            None => None,
        };
        // the gate ends the helper by closing its stdin
        static END: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        std::thread::spawn(|| {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sink);
            END.store(true, Ordering::Relaxed);
        });
        window.makeKeyAndOrderFront(None);
        app.finishLaunching();
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        let start = std::time::Instant::now();
        let mut said = false;
        while start.elapsed().as_secs_f64() < seconds {
            if END.load(Ordering::Relaxed) {
                let mut back = -1;
                if let Some(b) = &before {
                    // 2 = NSApplicationActivateIgnoringOtherApps
                    let _: bool = msg_send![&**b, activateWithOptions: 2usize];
                    back = msg_send![&**b, processIdentifier];
                }
                window.orderOut(None);
                let t = std::time::Instant::now();
                while t.elapsed().as_secs_f64() < 1.0 && is_front_app() {
                    pump(&app);
                }
                println!(
                    "busy-user: end, front given back to pid {back}, helper still in front: {}",
                    is_front_app()
                );
                let _ = std::io::Write::flush(&mut std::io::stdout());
                return 0;
            }
            pump(&app);
            // the gate reads one line: as soon as the helper is the active app, else after 3 s with what it is (a locked
            // screen lets no app become active)
            // active: the app in front as the system sees it (see is_front_app); its one window then has the keys
            let (active, key) = (app.isActive() || is_front_app(), window.isKeyWindow());
            if !said && (active || start.elapsed().as_secs_f64() > 3.0) {
                said = true;
                println!("busy-user: pid={} active={active} key={key}", std::process::id());
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
        }
    }
    0
}

pub fn run(bundle: &str, files: &[String], rest: &[String]) -> i32 {
    let mode = args_value(rest, "--editor-mode").unwrap_or_else(|| "ready".into());
    let cycles: usize = args_value(rest, "--cycles").and_then(|v| v.parse().ok()).unwrap_or(1);
    let archive = args_value(rest, "--archive");
    // #568: the archive the host holds and restores into the document (the stage
    // `doc-archive-document-pending`): the copies of the document data are set before the page
    // of the editor boots, so its record races the apply of the worker
    let restore_archive = args_value(rest, "--restore-archive");
    let restore_first = arg_flag(rest, "--restore-first");
    // #1012 (mode `song`): after the page's report `song` the host changes its tempo map and no clip
    let tempo_switch = arg_flag(rest, "--tempo-switch");
    let no_ara = arg_flag(rest, "--no-ara");
    let late_files = args_list(rest, "--late-files");
    let wait_sync = arg_flag(rest, "--wait-sync");
    let trigger_blind = arg_flag(rest, "--trigger-blind");
    let end_on_report = arg_flag(rest, "--end-on-report");
    let store_at_edit = args_value(rest, "--store-at-edit");
    // #806 (mode `candidates-window`, with `--restore-archive --restore-first --read-after-restore`): the host stores the archive at the
    // first row `window_page_cmd`, a write that the page sent while the plugin holds the window of the candidates rebuild open
    let store_in_window = args_value(rest, "--store-in-window");
    // M1b10 (mode `names`): after the page's first report the host renames region sequences
    // (`--rename-seq <j>=<name>`) and moves regions to other sequences (`--move-region <i>=<j>`)
    let renames: Vec<(usize, String)> = args_list(rest, "--rename-seq")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(j, n)| Some((j.parse().ok()?, n.to_string())))
        })
        .collect();
    let moves: Vec<(usize, usize)> = args_list(rest, "--move-region")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(i, j)| Some((i.parse().ok()?, j.parse().ok()?)))
        })
        .collect();
    // #795 (mode `names`): `--reorder-seq <j>=<n>` gives DAW track j the place n (`orderIndex`)
    let reorders: Vec<(usize, i32)> = args_list(rest, "--reorder-seq")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(j, n)| Some((j.parse().ok()?, n.parse().ok()?)))
        })
        .collect();
    // #725 (mode `song`): `--recolour-seq <j>=<r,g,b>` and `--rename-region <i>=<name>`
    let recolours: Vec<(usize, [f32; 3])> = args_list(rest, "--recolour-seq")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(j, c)| Some((j.parse().ok()?, parse_colour(c)?)))
        })
        .collect();
    let region_renames: Vec<(usize, String)> = args_list(rest, "--rename-region")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(i, n)| Some((i.parse().ok()?, n.to_string())))
        })
        .collect();
    // M1c1: `--shift-region <i>=<song seconds>` moves region i in playback time only (no new analysis round), in mode
    // `delivery` after the page's report `delivery-ready`
    let shifts: Vec<(usize, f64)> = args_list(rest, "--shift-region")
        .iter()
        .filter_map(|v| {
            v.split_once('=')
                .and_then(|(i, p)| Some((i.parse().ok()?, p.parse().ok()?)))
        })
        .collect();
    // `--trim-region <i>=<start>,<length>`: region i keeps the source at the same song time but shows only that slice
    let trims: Vec<(usize, f64, f64)> = args_list(rest, "--trim-region")
        .iter()
        .filter_map(|v| {
            let (i, r) = v.split_once('=')?;
            let (a, d) = r.split_once(',')?;
            Some((i.parse().ok()?, a.parse().ok()?, d.parse().ok()?))
        })
        .collect();
    let region_spec = args_value(rest, "--region").and_then(|v| parse_region(&v).ok());
    // M1d4 (mode `firstopen`): `--enable-access-after <ms>:<k>` gives source k its samples access that long after the sources were added
    // (a DAW that gives the audio late); `--update-fail-reads <n>` makes the first n reads of the new audio of `--update-content-after` fail
    let access_after: Option<(u64, usize)> = args_value(rest, "--enable-access-after").and_then(|v| {
        v.split_once(':')
            .and_then(|(ms, k)| Some((ms.parse().ok()?, k.parse().ok()?)))
    });
    let update_fail_reads: Option<usize> = args_value(rest, "--update-fail-reads").and_then(|v| v.parse().ok());
    // M1d1 (mode `leftovers`): after the page's `leftovers` report the host replaces the audio of source k (`--update-content-after <k>:<wav>`)
    let update_after: Option<(usize, String)> = args_value(rest, "--update-content-after").and_then(|v| {
        v.split_once(':')
            .and_then(|(k, p)| Some((k.parse().ok()?, p.to_string())))
    });
    // M1b13 (mode `selection`): the steps of the host's view, `[<pre action of the page>@]<host step>` separated by `;`. The page does the
    // pre action (a pointer or key held down, the switch in the menu, a zoom) and then reports `sel-armed`; the host sends its step, the
    // page reports `sel-snap` with what it shows. The host step is described at `view_step`.
    let sel_steps: Vec<String> = args_value(rest, "--sel-steps")
        .map(|v| v.split(';').filter(|x| !x.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    // `--sel-pre <step>;<step>`: sent before the editor opens (the page must take it from the plugin when it opens)
    let sel_pre: Vec<String> = args_value(rest, "--sel-pre")
        .map(|v| v.split(';').filter(|x| !x.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    let mut sel_sent: usize;
    let mut view_handle: Option<ViewHandle> = None;
    let destroy_late: Option<usize> = args_value(rest, "--destroy-late").and_then(|v| v.parse().ok());
    let archive_window = args_value(rest, "--archive-window");
    // M1b7: the playback controller of the host (`--playback full|ignore|partial`, default none) and the
    // grid that a position request snaps to (`--snap <s>`). The mode must be set before the document
    // is made: the controller is part of the host instance.
    let playback = args_value(rest, "--playback").unwrap_or_else(|| "none".into());
    let snap: f64 = args_value(rest, "--snap").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    set_playback(
        match playback.as_str() {
            "full" => PbMode::Full,
            "ignore" => PbMode::Ignore,
            "partial" => PbMode::Partial,
            "nocycle" => PbMode::NoCycle,
            _ => PbMode::None,
        },
        snap,
    );
    // #817: the loop the host has at the start (`--cycle <start>,<duration>[,off]`, song seconds)
    if let Some(c) = args_value(rest, "--cycle") {
        set_cycle_initial(&c);
    }
    set_playback_delay(
        args_value(rest, "--playback-delay")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    );
    std::env::set_var("DS_ARA_EDITOR_MODE", &mode);
    if let Some(a) = args_value(rest, "--arg") {
        std::env::set_var("DS_ARA_EDITOR_ARG", a);
    }
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        eprintln!("editor: the host must run on the main thread");
        return 2;
    };
    unsafe {
        let app = NSApplication::sharedApplication(mtm);
        // #670: the test window never takes the keyboard from a user at the machine: an accessory app (no Dock
        // icon, no menu bar, never made active by itself) and a window that is ordered front but never made key.
        // `--host-activate` is the old way (a regular app that activates), only for the self-test of the focus check.
        let take_focus = rest.iter().any(|a| a == "--host-activate");
        FOCUS_FAKE.store(rest.iter().any(|a| a == "--focus-fake-active"), Ordering::Relaxed);
        app.setActivationPolicy(if take_focus {
            NSApplicationActivationPolicy::Regular
        } else {
            // Prohibited, not Accessory: the system gives the front to an accessory app with a window when no other
            // app is in front (seen in a gate run); an app with this policy cannot be made active at all
            NSApplicationActivationPolicy::Prohibited
        });
        eprintln!(
            "editor: focus mode {}",
            if take_focus {
                "activate (the host takes the focus, self-test only)"
            } else {
                "quiet (the app cannot be made active, window ordered front, never key)"
            }
        );
        // `--slot N`: the gate runs some hosts at the same time; each window has its own place, so no window covers
        // another one completely (the page of a covered window is not visible and draws nothing)
        let slot_step = rest
            .iter()
            .position(|a| a == "--slot")
            .and_then(|i| rest.get(i + 1))
            .and_then(|v| v.parse::<u8>().ok())
            .map_or(0.0, |n| f64::from(n) * 60.0);
        let rect = NSRect::new(
            NSPoint::new(120.0 + slot_step, 120.0 + slot_step),
            NSSize::new(1000.0, 640.0),
        );
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        let window: Retained<NSWindow> = if mode == "hostkeys" {
            // M1b12: the key stages use a window that records the keys that end at it
            let w: Retained<HostWindow> = msg_send![HostWindow::alloc(mtm), initWithContentRect: rect, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false];
            Retained::into_super(w)
        } else {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setReleasedWhenClosed(false);
        // M1b12: the key stages give the host a content view and a main menu that record every key that reaches them
        let mut slot_view: Option<Retained<NSView>> = None;
        let _host_commands = if mode == "hostkeys" {
            let hv: Retained<HostView> = msg_send![HostView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1000.0, 640.0))];
            window.setContentView(Some(&hv));
            // the plugin gets the right part of the window; the left strip (120 pt) is the host's own area
            let slot = NSView::initWithFrame(
                NSView::alloc(mtm),
                NSRect::new(NSPoint::new(120.0, 0.0), NSSize::new(880.0, 640.0)),
            );
            hv.addSubview(&slot);
            // a host view that takes the focus, at the top of the left strip (the click outside lands lower)
            let focus: Retained<HostFocusView> = msg_send![HostFocusView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::new(10.0, 500.0), NSSize::new(100.0, 100.0))];
            hv.addSubview(&focus);
            // a host view OVER a part of the plugin (an overlay, a resize grip): a plain view, it refuses the first responder
            let overlay = NSView::initWithFrame(
                NSView::alloc(mtm),
                NSRect::new(NSPoint::new(900.0, 500.0), NSSize::new(80.0, 80.0)),
            );
            hv.addSubview(&overlay);
            slot_view = Some(slot);
            Some(install_host_commands(&app, mtm))
        } else {
            None
        };
        window.orderFrontRegardless();
        window.setLevel(3);
        app.finishLaunching();
        if take_focus {
            window.makeKeyAndOrderFront(None);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }

        let mut shown = false;
        for _ in 0..25 {
            pump(&app);
        }
        // the page is "visible" to WebKit only while its window is not occluded
        eprintln!(
            "editor: window visible={} occlusion={:?} key={} app_active={}",
            window.isVisible(),
            window.occlusionState(),
            window.isKeyWindow(),
            app.isActive()
        );
        shown |= window.isVisible();
        let _ = shown;
        let rss_closed = rss_mb();
        let lib = match load(bundle) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let mut doc = match match restore_archive.as_deref() {
            Some(path) => std::fs::read(path)
                .map_err(|e| format!("editor: no readable --restore-archive {path}: {e}"))
                .and_then(|bytes| HostDoc::with_archive(&lib, bytes)),
            None => HostDoc::new(&lib),
        } {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        if restore_first && restore_archive.is_some() && !files.is_empty() {
            // #767: a saved project is opened: the sources are there, the archive is restored, nothing is requested
            match doc.add_only(files, "editor") {
                Ok((pairs, _)) => doc.pairs.extend(pairs),
                Err(e) => {
                    eprintln!("{e}");
                    return 2;
                }
            }
        } else if !files.is_empty() && mode != "open-first" {
            if let Err(e) = doc.add_and_analyse(files, "editor") {
                eprintln!("{e}");
                return 2;
            }
        }
        if restore_archive.is_some() {
            // #568: the restore sets the copies of the document data on the calling thread and
            // the worker applies them (`restore_project`) — from here the page of the editor
            // boots and its writes race the apply
            if let Err(e) = doc.restore() {
                eprintln!("{e}");
                return 2;
            }
            if restore_first && arg_flag(rest, "--read-after-restore") {
                // #771: a DAW reads the audio of the restored sources and requests no analysis (LUNA): the plugin repairs the tracks
                // from the archive, no round starts
                enable_access(doc.inst, &doc.pairs);
                pump_for(doc.inst, 800);
            }
        }
        let plugin = match clap_plugin_of(&lib) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        if !no_ara {
            let ext_id = CString::new(&ARA_PLUGIN_EXT_ID[..ARA_PLUGIN_EXT_ID.len() - 1]).unwrap();
            let ext = ((*plugin).get_extension.expect("get_extension"))(plugin, ext_id.as_ptr());
            if ext.is_null() {
                eprintln!("no ARA plugin extension");
                return 2;
            }
            let aext = ext as *const drumspike_ara::clap_ara_plugin_extension;
            let roles: ARAPlugInInstanceRoleFlags =
                (kARAPlaybackRendererRole | kARAEditorRendererRole | kARAEditorViewRole) as ARAPlugInInstanceRoleFlags;
            let pext = ((*aext).bind_to_document_controller.expect("bind"))(plugin, dc_ref_of(doc.inst), roles, roles);
            if pext.is_null() {
                eprintln!("bind_to_document_controller returned null");
                return 2;
            }
            view_handle = Some(ViewHandle {
                view: std::ptr::addr_of!((*pext).editorViewRef).read_unaligned(),
                iface: std::ptr::addr_of!((*pext).editorViewInterface).read_unaligned(),
            });
            if mode == "audition" {
                // #740: the instance plays the clips of the document while the host plays (the preview must not be mixed then)
                let rref = std::ptr::addr_of!((*pext).playbackRendererRef).read_unaligned();
                let riface = std::ptr::addr_of!((*pext).playbackRendererInterface).read_unaligned();
                if riface.is_null() {
                    eprintln!("audition: the plugin gave no playback renderer interface");
                    return 2;
                }
                for r in &(*doc.state).regions {
                    if !r.is_null() {
                        ((*riface).addPlaybackRegion.expect("addPlaybackRegion"))(rref, *r);
                    }
                }
            }
        }
        if let Some(h) = view_handle {
            for spec in &sel_pre {
                view_step(&doc, h, spec);
            }
        }
        let gui_id = CString::new("clap.gui").unwrap();
        let gui = ((*plugin).get_extension.expect("get_extension"))(plugin, gui_id.as_ptr()) as *const clap_plugin_gui;
        if gui.is_null() {
            eprintln!("the plugin has no clap.gui extension");
            return 2;
        }
        let cocoa = CString::new("cocoa").unwrap();

        // the audio thread of the `analyse` mode: blocks while the page's analysis runs
        let audio_stop = std::sync::Arc::new(AtomicBool::new(false));
        let audio_stats = std::sync::Arc::new(Mutex::new((0usize, 0usize, 0u128, 0u128)));
        let mut audio_thread = None;
        if mode == "analyse" || mode == "analyse-race" {
            ((*plugin).activate.expect("activate"))(plugin, SAMPLE_RATE, 64, 4096);
            ((*plugin).start_processing.expect("start_processing"))(plugin);
            let p = plugin as usize;
            let (stop, stats) = (audio_stop.clone(), audio_stats.clone());
            audio_thread = Some(std::thread::spawn(move || {
                let plugin = p as *const clap_plugin;
                let mut input = vec![0.0f32; FRAMES];
                let mut output = vec![0.0f32; FRAMES];
                let in_buf = clap_sys::audio_buffer::clap_audio_buffer {
                    data32: &mut input.as_mut_ptr(),
                    data64: std::ptr::null_mut(),
                    channel_count: 1,
                    latency: 0,
                    constant_mask: 0,
                };
                let mut out_buf = clap_sys::audio_buffer::clap_audio_buffer {
                    data32: &mut output.as_mut_ptr(),
                    data64: std::ptr::null_mut(),
                    channel_count: 1,
                    latency: 0,
                    constant_mask: 0,
                };
                let in_events = clap_sys::events::clap_input_events {
                    ctx: std::ptr::null_mut(),
                    size: Some(in_events_size),
                    get: Some(in_events_get),
                };
                let out_events = clap_sys::events::clap_output_events {
                    ctx: std::ptr::null_mut(),
                    try_push: Some(out_events_try_push),
                };
                let budget = Duration::from_secs_f64(FRAMES as f64 / SAMPLE_RATE);
                let mut n = 0i64;
                while !stop.load(Ordering::SeqCst) {
                    let process = clap_process {
                        steady_time: n,
                        frames_count: FRAMES as u32,
                        transport: std::ptr::null(),
                        audio_inputs: &in_buf,
                        audio_outputs: &mut out_buf,
                        audio_inputs_count: 1,
                        audio_outputs_count: 1,
                        in_events: &in_events,
                        out_events: &out_events,
                    };
                    let t0 = Instant::now();
                    let _ = ((*plugin).process.expect("process"))(plugin, &process);
                    let took = t0.elapsed();
                    if let Ok(mut s) = stats.lock() {
                        s.0 += 1;
                        if took > budget {
                            s.1 += 1;
                        }
                        s.2 = s.2.max(took.as_micros());
                        s.3 = budget.as_micros();
                    }
                    n += 1;
                    // a real host paces its blocks; this one runs at a tenth of real time
                    std::thread::sleep(budget / 10);
                }
            }));
        }

        // the transport thread of the `--transport` option (M1b5): starts when the page has booted
        let transport_kind = args_value(rest, "--transport").unwrap_or_else(|| "none".into());
        let transport_stop = std::sync::Arc::new(AtomicBool::new(false));
        let mut transport_thread: Option<std::thread::JoinHandle<Vec<Segment>>> = None;

        let mut opened = 0usize;
        let mut failed: Option<String> = None;
        let mut rss_open = 0.0;
        let mut window_visible = false;
        let ready_limit = Duration::from_secs(25);
        // mode `deliver` (M1c3) waits for the first use of the wav kinds, an edit and the files after it: minutes, not one
        let phase_limit = Duration::from_secs(
            if mode == "deliver"
                || mode == "exportrows"
                || mode == "compare"
                || mode == "compare-restore"
                || mode == "page-analyze"
            {
                300
            } else if mode == "firstopen" {
                150
            } else {
                60
            },
        );
        // #599 (mode deliver, `--arg close`): round 1 is the ordinary driver run; the host then closes the editor, watches the prepared folder until the
        // audio sets are gone, opens the editor again (round 2) and watches until they are back. It prints the rows `prepared_watch`.
        let close_arg = args_value(rest, "--arg");
        let quick = mode == "deliver" && close_arg.as_deref() == Some("close-quick"); // the editor opens again inside the grace period
        let close_run = mode == "deliver" && (close_arg.as_deref() == Some("close") || quick);
        let mut watch_before: (usize, usize, u64) = (0, 0, 0);
        for round in 1..=cycles {
            if !((*gui).create.expect("create"))(plugin, cocoa.as_ptr(), false) {
                failed = Some("gui create refused".into());
                break;
            }
            let parent_view = slot_view
                .as_ref()
                .map(|v| (&**v) as *const NSView as *mut c_void)
                .or_else(|| window.contentView().map(|v| (&*v) as *const NSView as *mut c_void))
                .unwrap_or(std::ptr::null_mut());
            let parent = clap_window {
                api: cocoa.as_ptr(),
                specific: clap_window_handle { cocoa: parent_view },
            };
            // #805 (mode `nowindow`): the parent view is in no window when `set_parent` is called, as the AU view of
            // clap-wrapper does. The plugin answers true and makes no web view; the host then puts the view into
            // its window and the page must report.
            let loose: Option<Retained<NSView>> = (mode == "nowindow").then(|| {
                NSView::initWithFrame(
                    NSView::alloc(mtm),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(880.0, 640.0)),
                )
            });
            let parent = match &loose {
                Some(v) => clap_window {
                    api: cocoa.as_ptr(),
                    specific: clap_window_handle {
                        cocoa: (&**v) as *const NSView as *mut c_void,
                    },
                },
                None => parent,
            };
            let opens_before = count_rows("editor_open", None);
            if parent_view.is_null() || !((*gui).set_parent.expect("set_parent"))(plugin, &parent) {
                failed = Some("gui set_parent refused (the web view did not build)".into());
                break;
            }
            if let Some(v) = &loose {
                // the plugin's rows reach the file a moment later
                for _ in 0..100 {
                    pump(&app);
                    if count_rows("editor_deferred", None) > 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                for _ in 0..15 {
                    pump(&app);
                }
                let (deferred, opens, failures) = (
                    count_rows("editor_deferred", None),
                    count_rows("editor_open", None) - opens_before,
                    count_rows("editor_failed", None),
                );
                eprintln!(
                    "nowindow: before the window: deferred {deferred}, editor_open {opens}, editor_failed {failures}"
                );
                if deferred != 1 || opens != 0 || failures != 0 {
                    failed = Some(format!(
                        "nowindow: with no window the plugin must defer (deferred {deferred}, editor_open {opens}, editor_failed {failures})"
                    ));
                    break;
                }
                if let Some(cv) = window.contentView() {
                    cv.addSubview(v);
                }
                for _ in 0..100 {
                    pump(&app);
                    if count_rows("editor_built_on_window", None) > 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                if count_rows("editor_built_on_window", None) != 1 {
                    failed = Some("nowindow: no web view was built when the view came into the window".into());
                    break;
                }
            }
            if !((*gui).show.expect("show"))(plugin) {
                failed = Some("gui show refused".into());
                break;
            }
            if mode == "hostkeys" && !((*gui).show.expect("show"))(plugin) {
                // a host may call show again while the page has the focus
                failed = Some("the second gui show refused".into());
                break;
            }
            let ready_before = count_rows("page_ready", None);
            let want_kind: Option<&str> = match mode.as_str() {
                "keys" | "focus" | "resize" | "measure" | "shell" | "analyse" | "bigpost" | "refuse" | "transport"
                | "playback" | "cycle" | "hit" | "menu" | "geometry" | "hostkeys" | "delivery" | "selection"
                | "exportdialog" | "deliver" | "exportrows" | "noara" | "compare" | "compare-restore"
                | "page-analyze" => Some(mode.as_str()),
                // the edit mode ends with the event report that follows the edit report
                "edit" => Some("edit-events"),
                // #568: the mode ends at the report that the page job was started (the editor
                // closes then; the job ends later)
                "edit-close" => Some("analyse-started"),
                // #568 N6: the page has set the document data (the editor closes then, the host stores)
                "doc-data-close" => Some("doc-data-set"),
                "analyse-race" => Some("analyse"),
                "edit-round" | "open-first" | "edit-region" => Some("follow"),
                // the page reports the names it got, the host renames and moves, the page reports again
                "names" => Some("names-after"),
                // #806: the page sends writes for a while, the host stores in the window; the page reports at the end
                "candidates-window" => Some("cw-end"),
                "leftovers" => Some("leftovers-after"),
                "audition" => Some("audition-after"),
                "firstopen" => Some("firstopen"),
                // M1b8: the page reports the rows it got, the host renames, moves, shifts and trims, the page reports again
                "song" => Some("song-after"),
                "edit-destroy" => Some("edit"),
                "net" => Some("now"),
                _ => None,
            };
            let reports_before = want_kind.map_or(0, |k| count_rows("page_report", Some(k)));
            let boots_before = count_rows("page_report", Some("boot"));
            let names_before = count_rows("page_report", Some("names"));
            let leftovers_before = count_rows("page_report", Some("leftovers"));
            let audition_before = count_rows("page_report", Some("audition"));
            let song_before = count_rows("page_report", Some("song"));
            let mut song_handled = false;
            let mut update_handled = false;
            let mut names_handled = false;
            let mut window_handled = false;
            let mut shift_handled = false;
            let sel_armed_before = count_rows("page_report", Some("sel-armed"));
            let sel_snap_before = count_rows("page_report", Some("sel-snap"));
            sel_sent = 0;
            let delivery_ready_before = count_rows("page_report", Some("delivery-ready"));
            let edits_before = count_rows("page_report", Some("edit"));
            let refuse_before = count_rows("page_report", Some("refuse"));
            let started_before = count_rows("page_report", Some("analyse-started"));
            let mut late_done = false;
            // #605: the end of the run has seen the page's report (the blind trigger waits for exactly this event)
            let mut end_saw_report = false;
            let mut access_done = false;
            let jobs_at_start = count_rows("job", None);
            let mut edit_handled = false;
            let mut destroyed_jobs: Option<usize> = None;
            if round == 1 {
                // WebKit draws a page only while its window is not occluded: a locked screen
                // hides every window, and the page is then suspended
                for _ in 0..20 {
                    pump(&app);
                }
                window_visible = window.occlusionState().0 & 2 != 0;
            }
            let t0 = Instant::now();
            let limit = if mode == "measure" && !window_visible {
                Duration::from_secs(20)
            } else if want_kind.is_some() {
                phase_limit
            } else {
                ready_limit
            };
            let mut schedule = schedule_of(&mode);
            // M1b12: the key steps start when the page says it is ready (its transport is wired)
            let hk_ready_before = count_rows("page_report", Some("hostkeys-ready"));
            let mut hk_started = false;
            let mut resized = 0usize;
            let mut clicks_done = 0usize;
            let mut saved_resp: Option<Retained<NSResponder>> = None;
            let mut got = false;
            while t0.elapsed() < limit {
                if close_run && round == 2 {
                    let dir = std::env::var("DS_ARA_CACHE")
                        .ok()
                        .and_then(|c| find_prepared(std::path::Path::new(&c), 6));
                    let t = Instant::now();
                    let mut now = (0, 0, 0);
                    while t.elapsed() < Duration::from_secs(15) {
                        pump(&app);
                        now = dir.as_deref().map_or((0, 0, 0), prepared_counts);
                        if quick && t.elapsed() >= Duration::from_millis(1500) {
                            break; // the sets were never removed: look again after a while, they must be the same files
                        }
                        if !quick && now.0 >= watch_before.0 && now.0 > 0 {
                            break;
                        }
                    }
                    println!(
                        "{{\"event\":\"prepared_watch\",\"phase\":\"reopened\",\"wav\":{},\"mid\":{},\"bytes\":{},\"want_wav\":{},\"ms\":{},\"sig\":{}}}",
                        now.0, now.1, now.2, watch_before.0, t.elapsed().as_millis(), dir.as_deref().map_or(0, prepared_sig)
                    );
                    got = true;
                    break;
                }
                let elapsed = t0.elapsed().as_millis() as u64;
                let due: Vec<Action> = schedule
                    .iter()
                    .filter(|(at, _)| *at <= elapsed)
                    .map(|(_, a)| *a)
                    .collect();
                schedule.retain(|(at, _)| *at > elapsed);
                if mode == "hostkeys"
                    && !hk_started
                    && count_rows("page_report", Some("hostkeys-ready")) > hk_ready_before
                {
                    hk_started = true;
                    schedule = hostkeys_steps()
                        .into_iter()
                        .enumerate()
                        .map(|(i, a)| (elapsed + 600 + i as u64 * HK_GAP_MS, a))
                        .collect();
                }
                if !due.is_empty() && mode == "hostkeys" {
                    // the first responder after the step before (a Tab may have moved it)
                    let prev = KEY_STEP.lock().unwrap().clone();
                    if !prev.is_empty() {
                        let first = window
                            .firstResponder()
                            .map(|r| r.class().name().to_string_lossy().into_owned())
                            .unwrap_or_default();
                        FIRST_RESPONDER.lock().unwrap().push((prev, first));
                    }
                }
                for a in due {
                    match a {
                        Action::Key(code, flags) => post_key(code, flags, &app, &window),
                        Action::Hk(label, code, chars, ignoring, flags) => {
                            set_step(label);
                            POSTED_KEYS.lock().unwrap().push((label.to_string(), code, flags));
                            post_key_chars(code, chars, ignoring, flags, false, &app, &window);
                        }
                        Action::HkSlow(label, code, chars, ignoring, flags) => {
                            set_step(label);
                            POSTED_KEYS.lock().unwrap().push((label.to_string(), code, flags));
                            post_key_chars(code, chars, ignoring, flags, false, &app, &window);
                            std::thread::sleep(Duration::from_millis(400));
                        }
                        Action::Flags(label, flags) => {
                            set_step(label);
                            POSTED_KEYS.lock().unwrap().push((label.to_string(), 0, flags));
                            if let Some(ev) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                                NSEventType::FlagsChanged,
                                NSPoint::new(0.0, 0.0),
                                NSEventModifierFlags(flags as usize),
                                objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
                                window.windowNumber(),
                                None,
                                &objc2_foundation::NSString::from_str(""),
                                &objc2_foundation::NSString::from_str(""),
                                false,
                                55,
                            ) {
                                app.sendEvent(&ev);
                            }
                        }
                        Action::HkRepeat(label, code, chars, ignoring, flags) => {
                            set_step(label);
                            POSTED_KEYS.lock().unwrap().push((label.to_string(), code, flags));
                            post_key_chars(code, chars, ignoring, flags, true, &app, &window);
                        }
                        Action::Mouse(label, x, y) => {
                            set_step(label);
                            POSTED_KEYS.lock().unwrap().push((label.to_string(), 0, 0));
                            post_click_window(&app, &window, x, y);
                        }
                        Action::Menu(label) => {
                            set_step(label);
                            POSTED_KEYS.lock().unwrap().push((label.to_string(), 0, 0));
                            // what a click on a menu item with no target sends
                            // the action comes later than 2 s after the last key of the plugin (a menu click long after a key)
                            std::thread::sleep(Duration::from_millis(2200));
                            // the action goes down the responder chain from the first responder, as the application does for a menu item with no target
                            let done: bool = match window.firstResponder() {
                                Some(r) => {
                                    msg_send![&*r, tryToPerform: sel!(hostSave:), with: std::ptr::null::<AnyObject>()]
                                }
                                None => false,
                            };
                            FIRST_RESPONDER
                                .lock()
                                .unwrap()
                                .push(("menu-action-sent".to_string(), format!("{done}")));
                        }
                        Action::ClickOut => {
                            set_step("click-out");
                            POSTED_KEYS.lock().unwrap().push(("click-out".into(), 0, 0));
                            saved_resp = window.firstResponder();
                            if let Some(cv) = window.contentView() {
                                window.makeFirstResponder(Some(&*cv));
                            }
                        }
                        Action::ClickIn => {
                            set_step("click-in");
                            POSTED_KEYS.lock().unwrap().push(("click-in".into(), 0, 0));
                            post_click(&app, &window);
                            if let Some(r) = &saved_resp {
                                window.makeFirstResponder(Some(&**r));
                            }
                        }
                    }
                }
                if mode == "resize" {
                    if resized == 0 && elapsed >= 2000 {
                        window.setFrame_display(
                            NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(1400.0, 850.0)),
                            true,
                        );
                        resized = 1;
                    } else if resized == 1 && elapsed >= 4000 {
                        window
                            .setFrame_display(NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(760.0, 480.0)), true);
                        resized = 2;
                    }
                }
                if matches!(mode.as_str(), "hit" | "menu" | "geometry") {
                    // M1b11: the driver of the page asks the host for what only a host can do: a window of another
                    // size (below and above the 520 px of the low window) and a real click of the pointer
                    if resized == 0 && count_rows("page_report", Some("host-low")) > 0 {
                        window.setFrame_display(
                            NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(1100.0, 420.0)),
                            true,
                        );
                        resized = 1;
                    } else if resized == 1 && count_rows("page_report", Some("host-high")) > 0 {
                        window.setFrame_display(
                            NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(1100.0, 860.0)),
                            true,
                        );
                        resized = 2;
                    } else if resized == 2 && count_rows("page_report", Some("host-strip")) > 0 {
                        // #689: a strip of 900 x 180 points (the frame is 32 points higher: the title bar)
                        window
                            .setFrame_display(NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(900.0, 212.0)), true);
                        resized = 3;
                    }
                    let asked = count_rows("page_report", Some("host-click"));
                    if asked > clicks_done {
                        clicks_done = asked;
                        if let Some(r) = rows()
                            .iter()
                            .rev()
                            .find(|r| r["event"] == "page_report" && r["kind"] == "host-click")
                        {
                            let (x, y) = (
                                r["report"]["x"].as_f64().unwrap_or(0.0),
                                r["report"]["y"].as_f64().unwrap_or(0.0),
                            );
                            let n = r["report"]["count"].as_i64().unwrap_or(1) as isize;
                            post_click_at(&app, &window, x, y, n);
                        }
                    }
                }
                if !window_handled && mode == "candidates-window" && count_rows("window_page_cmd", None) > 0 {
                    window_handled = true;
                    if let Some(path) = &store_in_window {
                        match doc.store() {
                            Ok(blob) => {
                                let _ = std::fs::write(path, &blob);
                                println!("{{\"event\":\"stored_in_window\",\"bytes\":{}}}", blob.len());
                            }
                            Err(e) => {
                                failed = Some(e);
                                break;
                            }
                        }
                    }
                }
                if !edit_handled && count_rows("page_report", Some("edit")) > edits_before && mode.starts_with("edit") {
                    edit_handled = true;
                    if let Some(path) = &store_at_edit {
                        // the archive is stored the moment the page's edit is answered
                        match doc.store() {
                            Ok(blob) => {
                                let _ = std::fs::write(path, &blob);
                                println!("{{\"event\":\"stored_at_edit\",\"bytes\":{}}}", blob.len());
                            }
                            Err(e) => {
                                failed = Some(e);
                                break;
                            }
                        }
                    }
                    if mode == "edit-destroy" {
                        got = true;
                        break; // the editor and the document close at once
                    }
                    if mode == "edit-region" {
                        let name = rows()
                            .iter()
                            .rev()
                            .find(|r| r["event"] == "page_report" && r["kind"] == "edit")
                            .and_then(|r| r["report"]["name"].as_str().map(str::to_string))
                            .unwrap_or_default();
                        let at = files.iter().position(|f| stem_safe(f) == name);
                        if let (Some(i), Some((a, d, p))) = (at, region_spec) {
                            let jobs_before = count_rows("job", None);
                            update_region(&doc, i, a, d, p);
                            let t = Instant::now();
                            while t.elapsed() < Duration::from_secs(30) && count_rows("job", None) <= jobs_before {
                                pump(&app);
                                doc_pump(&doc);
                            }
                        } else {
                            failed = Some(format!("no source for the edited track {name:?} or no --region"));
                            break;
                        }
                    }
                }
                if mode == "delivery"
                    && !shift_handled
                    && count_rows("page_report", Some("delivery-ready")) > delivery_ready_before
                {
                    shift_handled = true;
                    for (i, p) in &shifts {
                        shift_region(doc.inst, doc.state, *i, *p);
                    }
                    for (i, a, d) in &trims {
                        trim_region(doc.inst, doc.state, *i, *a, *d);
                    }
                }
                if mode == "selection" {
                    // M1b13: the host sends step k when the page is armed for it (its pre action is done), and the next one when
                    // the page has reported what it showed for step k
                    let armed = count_rows("page_report", Some("sel-armed")) - sel_armed_before;
                    let snapped = count_rows("page_report", Some("sel-snap")) - sel_snap_before;
                    if sel_sent < sel_steps.len() && armed > sel_sent && snapped >= sel_sent {
                        let step = &sel_steps[sel_sent];
                        let spec = step.split_once('@').map_or(step.as_str(), |(_, h)| h);
                        match view_handle {
                            Some(h) => view_step(&doc, h, spec),
                            None => {
                                failed = Some("the selection mode needs the ARA view of the plugin".into());
                                break;
                            }
                        }
                        sel_sent += 1;
                    }
                }
                if mode == "leftovers"
                    && !update_handled
                    && count_rows("page_report", Some("leftovers")) > leftovers_before
                {
                    update_handled = true;
                    if let Some((k, path)) = &update_after {
                        if let Err(e) = update_source_content(&doc, *k, path) {
                            failed = Some(e);
                            break;
                        }
                    }
                }
                if mode == "audition"
                    && !AUD_PLAY.load(Ordering::SeqCst)
                    && count_rows("page_report", Some("audition")) > audition_before
                {
                    // the page has heard its previews: the host plays from song 0 now (false before this report)
                    AUD_PLAY.store(true, Ordering::SeqCst);
                }
                if mode == "names" && !names_handled && count_rows("page_report", Some("names")) > names_before {
                    names_handled = true;
                    for (j, name) in &renames {
                        rename_sequence(doc.inst, doc.state, *j, name);
                    }
                    for (j, n) in &reorders {
                        reorder_sequence(doc.inst, doc.state, *j, *n);
                    }
                    for (i, j) in &moves {
                        move_region(doc.inst, doc.state, *i, *j);
                    }
                    // #772: a new name of a clip (the DAW track name stays)
                    for (i, n) in &region_renames {
                        rename_region(doc.inst, doc.state, *i, n);
                    }
                }
                if mode == "song" && !song_handled && count_rows("page_report", Some("song")) > song_before {
                    song_handled = true;
                    if tempo_switch {
                        switch_tempo(doc.inst);
                    }
                    for (j, name) in &renames {
                        rename_sequence(doc.inst, doc.state, *j, name);
                    }
                    for (i, j) in &moves {
                        move_region(doc.inst, doc.state, *i, *j);
                    }
                    for (i, p) in &shifts {
                        shift_region(doc.inst, doc.state, *i, *p);
                    }
                    for (i, a, d) in &trims {
                        trim_region(doc.inst, doc.state, *i, *a, *d);
                    }
                    for (j, c) in &recolours {
                        recolour_sequence(doc.inst, doc.state, *j, *c);
                    }
                    for (i, n) in &region_renames {
                        rename_region(doc.inst, doc.state, *i, n);
                    }
                }
                if mode == "analyse-race" && destroyed_jobs.is_none() {
                    if let Some(i) = destroy_late {
                        if count_rows("page_report", Some("analyse-started")) > started_before {
                            destroyed_jobs = Some(count_rows("job", None));
                            if let Err(e) = doc.destroy_source(i) {
                                failed = Some(e);
                                break;
                            }
                            if let Some(path) = &archive_window {
                                // a store while the page's job still runs and the track is not gone yet
                                match doc.store() {
                                    Ok(blob) => {
                                        let _ = std::fs::write(path, &blob);
                                        println!("{{\"event\":\"stored_in_window\",\"bytes\":{}}}", blob.len());
                                    }
                                    Err(e) => {
                                        failed = Some(e);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                if !late_done && !late_files.is_empty() {
                    let trigger = match mode.as_str() {
                        "open-first" | "firstopen" => count_rows("page_report", Some("boot")) > boots_before,
                        "edit-round" => count_rows("page_report", Some("edit")) > edits_before,
                        "refuse" => {
                            count_rows("page_report", Some("refuse")) > refuse_before
                                && (!trigger_blind || end_saw_report)
                        }
                        "analyse-race" => count_rows("page_report", Some("analyse-started")) > started_before,
                        _ => false,
                    };
                    if trigger {
                        late_done = true;
                        // the editor stays alive while the host works (its page waits)
                        let jobs_before = count_rows("job", None);
                        // M1d4 (mode `firstopen`): the sources are added and requested, nothing is waited for: the page shows the states
                        // while the plugin reads and analyses, and the host pumps in the loop below
                        let added = if mode == "firstopen" {
                            doc.add_and_request(&late_files, "late")
                                .map(|(p, _)| doc.pairs.extend(p))
                        } else {
                            doc.add_and_analyse(&late_files, "late")
                        };
                        if let Err(e) = added {
                            failed = Some(e);
                            break;
                        }
                        // the source is complete a moment before the plugin writes the row of its
                        // round: wait for the row, so the report is whole when the run ends
                        // #583 (mode `refuse`): the row must be the round of the late files: a job row that lists every
                        // source of the document (an earlier round has fewer tracks, so a row of the first round
                        // that is written late cannot satisfy the wait)
                        // (false before the action: no row can list more tracks than the document had sources)
                        let (want_tracks, seen) = if mode == "refuse" {
                            (doc.pairs.len(), 0)
                        } else {
                            (0, jobs_before)
                        };
                        let late_row = |n: usize| {
                            count_rows_where("job", |r| {
                                r["project_tracks"].as_array().is_some_and(|t| t.len() >= want_tracks)
                            }) > n
                        };
                        let t = Instant::now();
                        while mode != "firstopen" && t.elapsed() < Duration::from_secs(20) && !late_row(seen) {
                            pump(&app);
                        }
                        if mode != "firstopen" && !late_row(seen) {
                            failed = Some(format!(
                                "time limit: the plugin wrote no row for the round of the late files within 20 s ({} sources in the document)",
                                doc.pairs.len()
                            ));
                            break;
                        }
                    }
                }
                if transport_thread.is_none()
                    && transport_kind != "none"
                    && count_rows("page_report", Some("boot")) > boots_before
                {
                    ((*plugin).activate.expect("activate"))(plugin, SAMPLE_RATE, 64, 4096);
                    ((*plugin).start_processing.expect("start_processing"))(plugin);
                    transport_thread = Some(spawn_transport(
                        plugin as usize,
                        &transport_kind,
                        transport_stop.clone(),
                    ));
                }
                if mode == "firstopen" {
                    // M1d4: the host asks for the model updates (the plugin reads again there), enables the access of one source late and
                    // replaces the audio of one source after the first round, when the command line says so
                    doc_pump(&doc);
                    if !access_done {
                        if let Some((ms, k)) = access_after {
                            if t0.elapsed().as_millis() as u64 >= ms && doc.pairs.len() > k {
                                access_done = true;
                                let dc = iface_of(doc.inst);
                                (dc.enableAudioSourceSamplesAccess
                                    .expect("enableAudioSourceSamplesAccess"))(
                                    dc_ref_of(doc.inst), doc.pairs[k].0, 1
                                );
                                println!("{{\"event\":\"host_access_late\",\"source\":{k}}}");
                            }
                        }
                    }
                    if !update_handled && count_rows("job", None) > jobs_at_start && late_done {
                        update_handled = true;
                        if let Some((k, path)) = &update_after {
                            if let Some(n) = update_fail_reads {
                                *FAIL_READS.lock().unwrap() = Some((*k, n));
                            }
                            if let Err(e) = update_source_content(&doc, *k, path) {
                                failed = Some(e);
                                break;
                            }
                        }
                    }
                }
                pump(&app);
                let ready_now = count_rows("page_ready", None) > ready_before;
                if want_kind == Some("refuse") && count_rows("page_report", Some("refuse")) > refuse_before {
                    end_saw_report = true;
                }
                let done = match want_kind {
                    Some("analyse") if destroy_late.is_some() => {
                        count_rows("page_report", Some("analyse")) > reports_before
                            && destroyed_jobs.is_some_and(|j| count_rows("job", None) > j)
                    }
                    // #583: the mode `refuse` adds its late files when the refuse report is there; the same report
                    // must not end the run before that happened (the report can land in the pump above, after the
                    // trigger was looked at: the run then ended with no later round). The wait is false until the
                    // late files are added (`late_done`), and bounded by `limit`.
                    Some("refuse") if !late_files.is_empty() && !end_on_report => {
                        late_done && count_rows("page_report", Some("refuse")) > refuse_before
                    }
                    Some(k) => count_rows("page_report", Some(k)) > reports_before,
                    // the ready mode waits for the page's boot report too (the driver sends it
                    // right after the ready call)
                    None => ready_now && count_rows("page_report", Some("boot")) > boots_before,
                };
                if done {
                    got = true;
                    break;
                }
            }
            // the report of the edit may arrive inside the same pump that ends the wait (the
            // edit-destroy mode): the archive of that moment is stored here then
            if got && !edit_handled && mode == "edit-destroy" {
                if let Some(path) = &store_at_edit {
                    match doc.store() {
                        Ok(blob) => {
                            let _ = std::fs::write(path, &blob);
                            println!("{{\"event\":\"stored_at_edit\",\"bytes\":{}}}", blob.len());
                        }
                        Err(e) => failed = Some(e),
                    }
                }
            }
            if got && mode == "names" {
                // the notes after the rename and the move: the same notes as before them
                doc.print_all_notes("after-names", None);
            }
            if round == 1 && got {
                // let the page settle, then the first memory sample with the editor open
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(1500) {
                    pump(&app);
                }
                rss_open = rss_mb();
            }
            if got && (mode == "edit" || mode == "song") && wait_sync {
                // the plugin reads the events again on its worker; wait for its row
                let t = Instant::now();
                while t.elapsed() < Duration::from_secs(15) && count_rows("page_sync", None) == 0 {
                    pump(&app);
                    doc_pump(&doc);
                }
                // the host asks for the plugin's model updates a few times (the notification of
                // a source whose notes changed comes in `notifyModelUpdates`)
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(500) {
                    pump(&app);
                    doc_pump(&doc);
                }
            }
            if got && mode == "song" {
                // M1b8: the notes for the host after the page's edit (the first notes of the run are made before any edit)
                doc.print_all_notes("after-song", None);
            }
            let watch_dir = if mode == "deliver" {
                std::env::var("DS_ARA_CACHE")
                    .ok()
                    .and_then(|c| find_prepared(std::path::Path::new(&c), 6))
            } else {
                None
            };
            if mode == "deliver" && round == 1 && got {
                // the folder as it is while the editor is open (the closing editor removes the audio sets: a check after the run sees the later state)
                watch_before = watch_dir.as_deref().map_or((0, 0, 0), prepared_counts);
                let names: Vec<String> = watch_dir
                    .as_deref()
                    .and_then(|d| std::fs::read_dir(d).ok())
                    .map(|r| {
                        let mut v: Vec<String> = r
                            .flatten()
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect();
                        v.sort();
                        v
                    })
                    .unwrap_or_default();
                println!(
                    "{{\"event\":\"prepared_watch\",\"phase\":\"open\",\"wav\":{},\"mid\":{},\"bytes\":{},\"names\":{},\"sig\":{}}}",
                    watch_before.0,
                    watch_before.1,
                    watch_before.2,
                    serde_json::to_string(&names).unwrap_or_else(|_| "[]".into()),
                    watch_dir.as_deref().map_or(0, prepared_sig)
                );
            }
            ((*gui).destroy.expect("gui.destroy"))(plugin);
            if mode == "edit-close" && got {
                // #568: the editor is closed while the job of the page runs. The plugin records
                // the result of the job on its own (the watcher of #568); the wait is bounded and
                // false before its action: the row of the record decides, never a sleep.
                let t = Instant::now();
                let mut seen = false;
                while t.elapsed() < Duration::from_secs(45) {
                    pump(&app);
                    doc_pump(&doc);
                    if count_rows("late_job_synced", None) > 0 {
                        seen = true;
                        break;
                    }
                }
                println!(
                    "{{\"event\":\"late_sync_wait\",\"seen\":{},\"ms\":{}}}",
                    seen,
                    t.elapsed().as_millis()
                );
            }
            if quick && round == 1 && got {
                // inside the grace period: the editor opens again after a pause that is longer than a tick of the worker and much shorter than the period
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(600) {
                    pump(&app);
                }
            } else if close_run && round == 1 && got {
                // the editor is closed: the worker removes the audio sets by itself; the host only looks at the disk
                let t = Instant::now();
                let mut now = watch_before;
                while t.elapsed() < Duration::from_secs(8) {
                    pump(&app);
                    now = watch_dir.as_deref().map_or((0, 0, 0), prepared_counts);
                    if now.0 == 0 {
                        break;
                    }
                }
                println!(
                    "{{\"event\":\"prepared_watch\",\"phase\":\"closed\",\"wav\":{},\"mid\":{},\"bytes\":{},\"ms\":{}}}",
                    now.0, now.1, now.2, t.elapsed().as_millis()
                );
            }
            if !got {
                failed = Some(format!(
                    "no page report after {} s (phase {mode}, round {round})",
                    limit.as_secs()
                ));
                break;
            }
            opened += 1;
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(100) {
                pump(&app);
            }
        }
        // the editor is closed: let queued main-thread jobs run, then the last sample
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(1500) {
            pump(&app);
        }
        let rss_after = rss_mb();
        if let Some(h) = args_value(rest, "--hold").and_then(|v| v.parse::<u64>().ok()) {
            // a debugging aid: stay alive so `leaks <pid>` or `vmmap <pid>` can look
            eprintln!("editor: holding pid {}", std::process::id());
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(h) {
                pump(&app);
            }
        }
        transport_stop.store(true, Ordering::SeqCst);
        if let Some(h) = transport_thread {
            let segments = h.join().unwrap_or_default();
            ((*plugin).stop_processing.expect("stop_processing"))(plugin);
            ((*plugin).deactivate.expect("deactivate"))(plugin);
            let list: Vec<String> = segments
                .iter()
                .map(|g| {
                    format!(
                        "{{\"wall_ms\":{:.3},\"playing\":{},\"song\":{:.6}}}",
                        g.wall_ms, g.playing, g.song
                    )
                })
                .collect();
            println!(
                "{{\"event\":\"transport_script\",\"kind\":{transport_kind:?},\"segments\":[{}]}}",
                list.join(",")
            );
            if transport_kind == "audition" {
                println!("{}", audition_verdict(&doc));
            }
        }
        if playback != "none" {
            println!("{}", playback_row(&playback, snap));
        }
        if mode == "hostkeys" {
            println!("{}", key_record_row());
        }
        audio_stop.store(true, Ordering::SeqCst);
        if let Some(h) = audio_thread {
            let _ = h.join();
            ((*plugin).stop_processing.expect("stop_processing"))(plugin);
            ((*plugin).deactivate.expect("deactivate"))(plugin);
        }
        if failed.is_none() {
            if let Some(path) = &archive {
                doc_pump(&doc);
                match doc.store() {
                    Ok(blob) => {
                        let _ = std::fs::write(path, &blob);
                        println!("{{\"event\":\"stored\",\"bytes\":{}}}", blob.len());
                    }
                    Err(e) => failed = Some(e),
                }
            }
        }
        ((*plugin).destroy.expect("destroy"))(plugin);
        doc.close();
        ((*lib.entry).deinit.expect("deinit"))();
        let audio = audio_stats.lock().map(|s| *s).unwrap_or_default();
        println!(
            "{{\"event\":\"editor_run\",\"mode\":{mode:?},\"cycles\":{cycles},\"opened\":{opened},\"ok\":{},\"why\":{:?},\"window_visible\":{window_visible},\"rss_closed_mb\":{rss_closed:.1},\"rss_open_mb\":{rss_open:.1},\"rss_after_mb\":{rss_after:.1},\"audio_blocks\":{},\"audio_overruns\":{},\"audio_worst_us\":{},\"audio_budget_us\":{},\"content\":{},\"focus_samples\":{},\"focus_active\":{},\"focus_key\":{}}}",
            failed.is_none(),
            failed.clone().unwrap_or_default(),
            audio.0,
            audio.1,
            audio.2,
            audio.3,
            content_counters(),
            FOCUS_SAMPLES.load(Ordering::Relaxed),
            FOCUS_ACTIVE.load(Ordering::Relaxed),
            FOCUS_KEY.load(Ordering::Relaxed)
        );
        if failed.is_none() {
            0
        } else {
            2
        }
    }
}

/// The first index of `needle` in `hay`, bit for bit.
fn find_run(hay: &[f32], needle: &[f32]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let first = needle[0].to_bits();
    (0..=hay.len() - needle.len()).find(|&i| {
        hay[i].to_bits() == first
            && hay[i..i + needle.len()]
                .iter()
                .zip(needle)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    })
}

/// #740: what the plugin wrote to its output, judged against the source audio. For every request of the page that was answered
/// "played" while the host stood still: which sources hold the window `[round(start * rate), round(end * rate))` of the request
/// as exactly the run of samples the plugin wrote (and where). Then the samples that no window explains (the preview plays once
/// and ends), and the play: the first blocks of the play against the sum of the clips (the preview is not mixed in).
fn audition_verdict(doc: &HostDoc) -> String {
    let stopped = AUD_STOPPED.lock().unwrap().clone();
    let playing = AUD_PLAYING.lock().unwrap().clone();
    let state = unsafe { &*doc.state };
    let calls: Vec<serde_json::Value> = rows()
        .iter()
        .filter(|r| r["event"] == "page_report" && r["kind"] == "audition")
        .flat_map(|r| r["report"]["calls"].as_array().cloned().unwrap_or_default())
        .collect();
    let mut covered = vec![false; stopped.len()];
    let mut heard = Vec::new();
    for c in calls.iter().filter(|c| c["phase"] == "stopped" && c["played"] == true) {
        let (a, b) = (c["start"].as_f64().unwrap_or(0.0), c["end"].as_f64().unwrap_or(0.0));
        let mut found = Vec::new();
        for (i, src) in state.sources.iter().enumerate() {
            let Some(ch) = src.channels.first() else { continue };
            let rate = f64::from(src.rate);
            let n = ch.len() as i64;
            let (i0, i1) = (
                ((a.max(0.0) * rate).round() as i64).clamp(0, n),
                ((b * rate).round() as i64).clamp(0, n),
            );
            if i1 <= i0 {
                continue;
            }
            if let Some(at) = find_run(&stopped, &ch[i0 as usize..i1 as usize]) {
                for f in &mut covered[at..at + (i1 - i0) as usize] {
                    *f = true;
                }
                found.push(serde_json::json!({"source": i, "at": at, "frames": i1 - i0}));
            }
        }
        heard.push(serde_json::json!({"track": c["track"], "found": found}));
    }
    let stray = stopped.iter().zip(&covered).filter(|(v, c)| **v != 0.0 && !**c).count();
    let nonzero = stopped.iter().filter(|v| **v != 0.0).count();
    let (mut bad, mut sound, mut first_bad) = (0usize, 0usize, -1i64);
    for (n, v) in playing.iter().enumerate() {
        let want: f32 = state
            .sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (a, d, p) = state.region_meta.get(i).map_or((0.0, 0.0, 0.0), |m| m.times);
                render_expected(&s.channels, &[(a, d, p)], f64::from(s.rate), 0, n as i64)
            })
            .sum();
        if *v != 0.0 {
            sound += 1;
        }
        if (v - want).abs() > 1e-5 {
            bad += 1;
            if first_bad < 0 {
                first_bad = n as i64;
            }
        }
    }
    serde_json::json!({"event": "audition_out", "stopped_frames": stopped.len(), "stopped_nonzero": nonzero, "stray_nonzero": stray,
        "heard": heard, "playing_frames": playing.len(), "playing_nonzero": sound, "playing_bad": bad, "playing_first_bad": first_bad,
        "rates": state.sources.iter().map(|s| s.rate).collect::<Vec<_>>()})
    .to_string()
}

fn doc_pump(doc: &HostDoc) {
    unsafe { super::pump(doc.inst) }
}

fn stem_safe(file: &str) -> String {
    // the track name of a file: the app's `safe_name` of its stem
    let stem = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = String::new();
    let mut gap = false;
    for c in stem.chars() {
        if c.is_ascii() && (c.is_ascii_alphanumeric() || c == '-') {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

fn update_region(doc: &HostDoc, i: usize, a: f64, d: f64, p: f64) {
    unsafe {
        let dc = iface_of(doc.inst);
        let state = &*doc.state;
        if let Some(r) = state.regions.get(i) {
            let props = playback_props_for(state, i, a, d, p);
            (dc.updatePlaybackRegionProperties
                .expect("updatePlaybackRegionProperties"))(dc_ref_of(doc.inst), *r, &props);
        }
    }
}

/// One stretch of the host transport: the wall time (epoch ms) of its first block, whether it
/// plays, and the song position (seconds) at that block. In a playing stretch the position at
/// wall time `w` is `song + (w - wall_ms) / 1000`: the check computes the host's truth from it.
pub struct Segment {
    wall_ms: f64,
    playing: bool,
    song: f64,
}

/// The script of the transport: (start ms, playing, song position at the start). The `loop` kind
/// is made in code.
const SCRIPT: [(u64, bool, f64); 9] = [
    (0, false, 2.5),
    (1500, true, 2.5),
    (3300, false, 4.3),
    (4500, false, 3.2),
    (5500, true, 3.2),
    (6300, true, 2.2),
    (7500, false, 3.4),
    (8500, false, 1.0),
    (9500, false, 4.5),
];
const SCRIPT_END_MS: u64 = 11_500;
const LOOP_MS: u64 = 2_500;
const DEACTIVATE_MS: u64 = 2_000;

fn wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// The process calls of a host with a transport, paced like a real host (one block of `FRAMES`
/// every `FRAMES / SAMPLE_RATE` s, to absolute deadlines). `kind`: `script`, `loop`, or `null`
/// (calls that carry no transport).
fn spawn_transport(
    plugin_addr: usize,
    kind: &str,
    stop: std::sync::Arc<AtomicBool>,
) -> std::thread::JoinHandle<Vec<Segment>> {
    let kind = kind.to_string();
    std::thread::spawn(move || unsafe {
        let plugin = plugin_addr as *const clap_plugin;
        let mut input = vec![0.0f32; FRAMES];
        let mut output = vec![0.0f32; FRAMES];
        let in_buf = clap_sys::audio_buffer::clap_audio_buffer {
            data32: &mut input.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 1,
            latency: 0,
            constant_mask: 0,
        };
        let mut out_buf = clap_sys::audio_buffer::clap_audio_buffer {
            data32: &mut output.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 1,
            latency: 0,
            constant_mask: 0,
        };
        let in_events = clap_sys::events::clap_input_events {
            ctx: std::ptr::null_mut(),
            size: Some(in_events_size),
            get: Some(in_events_get),
        };
        let out_events = clap_sys::events::clap_output_events {
            ctx: std::ptr::null_mut(),
            try_push: Some(out_events_try_push),
        };
        let block = Duration::from_secs_f64(FRAMES as f64 / SAMPLE_RATE);
        let go = Instant::now();
        let mut transport: clap_sys::events::clap_event_transport = std::mem::zeroed();
        let mut segments: Vec<Segment> = Vec::new();
        let (mut seg_index, mut seg_block0) = (usize::MAX, 0u64);
        let mut k = 0u64;
        while !stop.load(Ordering::SeqCst) {
            let due = go + block * k as u32;
            let now = Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            }
            let t_ms = (block.as_secs_f64() * 1000.0 * k as f64) as u64;
            let (playing, start_song, index) = match kind.as_str() {
                // M1b7: the position and the play state are the playback controller's (`PB_STATE`)
                "follow" => {
                    let mut st = PB_STATE.lock().unwrap();
                    let now = (st.playing, st.song);
                    if st.playing {
                        st.song += FRAMES as f64 / SAMPLE_RATE;
                    }
                    (now.0, now.1, 0)
                }
                "loop" => (true, 0.0, (t_ms / LOOP_MS) as usize),
                // #740: stands still until `AUD_PLAY`, then plays from song 0
                "audition" => {
                    let p = AUD_PLAY.load(Ordering::SeqCst);
                    (p, 0.0, usize::from(p))
                }
                // plays from 2.5 s, then the host deactivates the plugin with no stopped process call
                "deactivate" => {
                    if t_ms >= DEACTIVATE_MS {
                        segments.push(Segment {
                            wall_ms: wall_ms(),
                            playing: false,
                            song: 2.5 + DEACTIVATE_MS as f64 / 1000.0,
                        });
                        ((*plugin).deactivate.expect("deactivate"))(plugin);
                        break;
                    }
                    (true, 2.5, 0)
                }
                _ => {
                    if t_ms >= SCRIPT_END_MS && kind == "script" {
                        break;
                    }
                    let i = SCRIPT.iter().rposition(|(at, _, _)| *at <= t_ms).unwrap_or(0);
                    (SCRIPT[i].1, SCRIPT[i].2, i)
                }
            };
            if index != seg_index {
                seg_index = index;
                seg_block0 = k;
                segments.push(Segment {
                    wall_ms: wall_ms(),
                    playing,
                    song: start_song,
                });
            }
            let song = start_song
                + if playing && kind != "follow" {
                    (k - seg_block0) as f64 * FRAMES as f64 / SAMPLE_RATE
                } else {
                    0.0
                };
            transport.flags = clap_sys::events::CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
                | if playing {
                    clap_sys::events::CLAP_TRANSPORT_IS_PLAYING
                } else {
                    0
                };
            transport.song_pos_seconds = (song * 2_147_483_648.0) as i64;
            // #817: the loop in beats only, as the VST3 wrapper gives it (the seconds of the loop stay 0)
            match cycle_beats_fixed() {
                Some((b0, b1, active)) => {
                    transport.flags |= clap_sys::events::CLAP_TRANSPORT_HAS_BEATS_TIMELINE
                        | if active {
                            clap_sys::events::CLAP_TRANSPORT_IS_LOOP_ACTIVE
                        } else {
                            0
                        };
                    transport.loop_start_beats = b0;
                    transport.loop_end_beats = b1;
                }
                None => {
                    transport.loop_start_beats = 0;
                    transport.loop_end_beats = 0;
                }
            }
            let process = clap_process {
                steady_time: (k * FRAMES as u64) as i64,
                frames_count: FRAMES as u32,
                transport: if kind == "null" { std::ptr::null() } else { &transport },
                audio_inputs: &in_buf,
                audio_outputs: &mut out_buf,
                audio_inputs_count: 1,
                audio_outputs_count: 1,
                in_events: &in_events,
                out_events: &out_events,
            };
            let _ = ((*plugin).process.expect("process"))(plugin, &process);
            if kind == "audition" {
                if playing {
                    let mut kept = AUD_PLAYING.lock().unwrap();
                    if kept.len() < AUD_PLAY_BLOCKS * FRAMES {
                        kept.extend_from_slice(&output);
                    }
                } else {
                    let mut kept = AUD_STOPPED.lock().unwrap();
                    if kept.len() < AUD_STOPPED_MAX {
                        kept.extend_from_slice(&output);
                    }
                }
            }
            k += 1;
        }
        segments
    })
}
