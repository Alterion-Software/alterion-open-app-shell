//! What the keyboard does, and letting people change it.
//!
//! Shortcuts are held as data rather than as a `match` over key events, so the
//! same table can drive the keyboard, be listed in the settings, be rebound,
//! and be written to the config file. A hard-coded match can do the first of
//! those and none of the rest.
//!
//! A binding is stored in the form it is shown in: `Ctrl+S`, `Alt+Shift+Right`,
//! `F2`. Matching a key press means rendering it the same way and comparing the
//! two strings. That keeps what the user sees, what the file holds, and what
//! the matcher compares all the same thing, so none of them can drift.

use std::collections::BTreeMap;

use gpui::{App, KeyBinding, Keystroke, Modifiers};

/// Something the keyboard can be pointed at: one of the application's
/// commands.
///
/// The list is the application's; the shell keeps the bindings, writes them
/// to the settings file and hands them to gpui.
pub trait Command: Copy + Ord + std::fmt::Debug + 'static {
    /// Every command, in the order the keyboard page lists them.
    const ALL: &'static [Self];

    /// The name the settings file knows the command by. Stable: changing
    /// one forgets everybody's binding for it.
    fn key(self) -> &'static str;

    /// What the command is bound to out of the box, if anything.
    fn default_binding(self) -> Option<&'static str>;

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|command| command.key() == key)
    }
}

gpui::actions!(
    alterion,
    [
        /// Escape, at the level of the window: close whatever floats.
        Cancel
    ]
);

/// Whether the "this is a command" modifier is held.
///
/// The bindings are all written with `Ctrl`, because that is what they are
/// called in the keyboard page and on the two platforms where that is the key.
/// A Mac keyboard does not work that way: the command key is Cmd, which gpui
/// calls `platform`, and reading only `control` meant that on macOS every
/// shortcut with a modifier resolved to the bare letter and nothing matched.
///
/// Ctrl is still accepted there as well as Cmd. Somebody who came from
/// Windows and presses the key they are used to gets what they meant, and
/// there is no binding it could be confused with.
fn is_accelerator(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform || modifiers.control
    } else {
        // Not `platform` here: that is the Windows key and the Super key,
        // which belong to the desktop rather than to this application.
        modifiers.control
    }
}

/// The punctuation keys a binding names in words, because the characters
/// themselves cannot be written in a binding: `+` separates its parts, and
/// `Alt+Shift+-` reads as a typing error.
///
/// Each is (name, the character it names, the key unshifted, the character
/// Shift makes of that key on a US layout, the keypad key). Project's outline shortcuts are Alt+Shift+Minus,
/// Alt+Shift+Plus and Alt+Shift+Asterisk, and which of these characters a
/// press arrives as depends on the platform: gpui on Linux reports
/// Alt+Shift+Minus as `alt-_`, with the Shift folded into the character,
/// where Windows and macOS report `alt-shift--`. A binding is installed
/// under every spelling, so it is one binding wherever it is pressed.
const SYMBOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("Minus", "-", "-", "_", "subtract"),
    ("Plus", "+", "=", "+", "add"),
    ("Asterisk", "*", "8", "*", "multiply"),
];

/// What a gpui key is called in the keymap, and whether the key itself
/// stands for Shift having been held, or `None` for anything that is not a
/// shortcut on its own, a bare modifier most of all.
fn key_name(key: &str, shift: bool) -> Option<(String, bool)> {
    for &(name, _, plain, shifted, keypad) in SYMBOLS {
        // A character only Shift makes stands for Shift having been held.
        if key == shifted {
            return Some((name.to_string(), true));
        }
        // Shift with the unshifted key is the key the name is for: Shift
        // with `=` is Plus, as it is printed on the key.
        if key == keypad || (key == plain && (shift || plain == "-")) {
            return Some((name.to_string(), false));
        }
    }
    if key == "=" {
        return Some(("Equal".to_string(), false));
    }
    let named = match key {
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "enter" => "Enter",
        "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "space" => "Space",
        "shift" | "control" | "alt" | "platform" | "function" | "" => return None,
        other => {
            if let Some(number) = other.strip_prefix('f')
                && let Ok(n) = number.parse::<u8>()
                && (1..=12).contains(&n)
            {
                return Some((format!("F{n}"), false));
            }
            // A single character key. gpui reports letters in lower case.
            let mut chars = other.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) => Some((c.to_uppercase().collect(), false)),
                _ => None,
            };
        }
    };
    Some((named.to_string(), false))
}

/// Render a key press the way a binding is written.
///
/// Returns `None` for a press that is only a modifier, so holding Ctrl on its
/// own is not treated as a shortcut or recorded as one. This is what the
/// keyboard page uses to record a new binding.
pub fn shortcut_for(keystroke: &Keystroke) -> Option<String> {
    let modifiers = &keystroke.modifiers;
    let (name, shifted) = key_name(&keystroke.key, modifiers.shift)?;
    let mut parts = Vec::new();
    if is_accelerator(modifiers) {
        parts.push("Ctrl");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift || shifted {
        parts.push("Shift");
    }
    parts.push(&name);
    Some(parts.join("+"))
}

/// A binding as gpui spells a keystroke, so it can be registered as a
/// `KeyBinding`. `Ctrl` becomes `secondary`, which gpui reads as Cmd on a Mac
/// and Ctrl elsewhere. `None` for a binding this cannot spell, which is
/// logged and left unbound rather than taking the whole keymap down.
pub fn to_gpui(binding: &str) -> Option<String> {
    gpui_spellings(binding).into_iter().next()
}

/// Every way gpui can report the press a binding is written for, the first
/// being [`to_gpui`]'s. One for most keys; several for the punctuation in
/// [`SYMBOLS`], whose Shift and keypad forms each platform reports in its
/// own way. Empty for a binding this cannot spell.
pub fn gpui_spellings(binding: &str) -> Vec<String> {
    let mut modifiers = Vec::new();
    let mut shift = false;
    let mut key = None;
    for part in binding.split('+') {
        match part {
            "Ctrl" => modifiers.push("secondary"),
            "Alt" => modifiers.push("alt"),
            "Shift" => shift = true,
            "" => return Vec::new(),
            other => {
                if key.is_some() {
                    return Vec::new();
                }
                key = Some(other);
            }
        }
    }
    let Some(key) = key else {
        return Vec::new();
    };
    let spell = |shift: bool, key: &str| {
        let mut parts = modifiers.clone();
        if shift {
            parts.push("shift");
        }
        parts.push(key);
        parts.join("-")
    };
    if let Some(&(_, character, plain, shifted, keypad)) = SYMBOLS.iter().find(|(name, ..)| *name == key) {
        return if shift {
            vec![
                // Windows and macOS: the key, with Shift.
                spell(true, plain),
                // Linux: the character Shift made, with the Shift folded in.
                spell(false, shifted),
                spell(true, shifted),
                // The keypad's own key, Shift and all.
                spell(true, keypad),
            ]
        } else {
            vec![spell(false, character), spell(false, keypad)]
        };
    }
    let key = match key {
        "Equal" => "=".to_string(),
        "PageUp" => "pageup".to_string(),
        "PageDown" => "pagedown".to_string(),
        other => other.to_ascii_lowercase(),
    };
    vec![spell(shift, &key)]
}

/// The key context the root view declares. Shortcuts are bound in it, so an
/// element deeper in the tree with its own binding for the same key (a text
/// input's Ctrl+C) wins while it has the focus, which is what made the old
/// build swallow shortcuts while a cell editor was open.
pub const CONTEXT: &str = "Workspace";

/// Register every binding in the map with gpui, replacing whatever was there.
///
/// Called at start up and again whenever the keyboard page changes a binding.
/// `extra` is the fixed bindings that are not part of the keymap (the text
/// inputs' editing keys, Escape), which are cleared with everything else and
/// so have to be put back each time; the editor's own keys go there too.
/// `run` is the application's one gpui action that carries a command.
pub fn install<A: Command>(
    map: &Keymap<A>,
    extra: impl FnOnce() -> Vec<KeyBinding>,
    run: impl Fn(A) -> Box<dyn gpui::Action>,
    cx: &mut App,
) {
    cx.clear_key_bindings();
    let mut bindings = extra();
    for &action in A::ALL {
        let Some(binding) = map.binding(action) else {
            continue;
        };
        let mut spellings = gpui_spellings(&binding);
        if spellings.is_empty() {
            crate::applog::applog!("keys: cannot bind {binding} to {action:?}");
            continue;
        }
        // On a Mac, Ctrl as well as Cmd. See `is_accelerator`.
        if cfg!(target_os = "macos") {
            let ctrl: Vec<String> = spellings
                .iter()
                .filter(|spelled| spelled.contains("secondary-"))
                .map(|spelled| spelled.replace("secondary-", "ctrl-"))
                .collect();
            spellings.extend(ctrl);
        }
        for spelling in spellings {
            let predicate = gpui::KeyBindingContextPredicate::parse(CONTEXT).ok().map(Into::into);
            match KeyBinding::load(&spelling, run(action), predicate, false, None, cx) {
                Ok(binding) => bindings.push(binding),
                Err(why) => crate::applog::applog!("keys: {spelling}: {why}"),
            }
        }
    }
    cx.bind_keys(bindings);
}

/// Keeps the keyboard with the view whose key context holds the shortcuts.
///
/// Every shortcut is bound in [`CONTEXT`], and a key press only reaches a
/// binding when the element holding the focus is drawn inside the view that
/// declares it. A dialog, the File menu or a cell editor takes the focus while
/// it is up, and when it goes away the focus is still on its handle: the
/// handle is alive (the dialog host and the File menu's fields are kept for
/// next time), so the focus is not "nothing", it is something that is no
/// longer drawn. gpui then dispatches the key from the window's root, outside
/// [`CONTEXT`], and every shortcut does nothing until something is clicked
/// that takes the focus. Indent and Outdent on Alt+Shift+Right and Left are
/// where people noticed.
///
/// The root view calls [`FocusHome::keep`] at the top of its render with
/// whether something that owns the keyboard is up. When that has just gone
/// away, or the focus has been on something not drawn in the view for two
/// frames running, the view takes the focus back.
#[derive(Default)]
pub struct FocusHome {
    away: bool,
    stray: Option<gpui::WeakFocusHandle>,
}

impl FocusHome {
    pub fn keep(&mut self, home: &gpui::FocusHandle, away: bool, window: &mut gpui::Window, cx: &mut App) {
        let came_back = std::mem::replace(&mut self.away, away) && !away;
        if away {
            self.stray = None;
            return;
        }
        let reclaim = match window.focused(cx) {
            None => true,
            Some(_) if came_back => true,
            // Drawn inside the view (the view itself, a ribbon field): fine.
            Some(_) if home.contains_focused(window, cx) => {
                self.stray = None;
                false
            }
            // Not in the last frame. Something that took the focus this
            // frame has not been drawn yet, so wait a frame before calling
            // it lost.
            Some(focused) => self.stray.replace(focused.downgrade()).is_some_and(|before| before == focused),
        };
        if reclaim {
            self.stray = None;
            window.focus(home, cx);
        }
    }
}

/// Which key press runs which action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap<A: Command> {
    /// Only the bindings that differ from the defaults are held here, so a
    /// later release can change a default and have it reach anyone who never
    /// touched that one.
    changed: BTreeMap<A, Option<String>>,
}

impl<A: Command> Default for Keymap<A> {
    fn default() -> Self {
        Keymap { changed: BTreeMap::new() }
    }
}

impl<A: Command> Keymap<A> {
    /// What an action is bound to, if anything.
    pub fn binding(&self, action: A) -> Option<String> {
        match self.changed.get(&action) {
            Some(binding) => binding.clone(),
            None => action.default_binding().map(str::to_string),
        }
    }

    /// Whether the user has moved this one off its default.
    pub fn is_customised(&self, action: A) -> bool {
        self.changed.contains_key(&action)
    }

    /// Bind an action, taking the key press off whatever else had it.
    ///
    /// Two actions on one key means one of them silently never runs, so the
    /// older binding is cleared rather than left to lose the race.
    pub fn bind(&mut self, action: A, shortcut: &str) -> Option<A> {
        let clash = self
            .action_for(shortcut)
            .filter(|existing| *existing != action);
        if let Some(existing) = clash {
            self.changed.insert(existing, None);
        }
        self.changed.insert(action, Some(shortcut.to_string()));
        clash
    }

    /// Leave an action with no binding at all.
    pub fn clear(&mut self, action: A) {
        self.changed.insert(action, None);
    }

    /// Put an action back to how it started.
    pub fn reset(&mut self, action: A) {
        self.changed.remove(&action);
    }

    /// Put every action back to how it started.
    pub fn reset_all(&mut self) {
        self.changed.clear();
    }

    /// Which action a key press runs.
    pub fn action_for(&self, shortcut: &str) -> Option<A> {
        A::ALL
            .iter()
            .copied()
            .find(|action| self.binding(*action).as_deref() == Some(shortcut))
    }

    /// The customised bindings, for writing to the config file. Defaults are
    /// left out so that changing one later still reaches people.
    pub fn customised(&self) -> impl Iterator<Item = (A, Option<&String>)> {
        self.changed
            .iter()
            .map(|(action, binding)| (*action, binding.as_ref()))
    }

    /// Read bindings back. An empty value means deliberately unbound.
    pub fn set_from_config(&mut self, key: &str, value: &str) {
        let Some(action) = A::from_key(key) else {
            return;
        };
        let value = value.trim();
        if value.is_empty() {
            self.changed.insert(action, None);
        } else {
            self.changed.insert(action, Some(value.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(text: &'static str) -> Keystroke {
        Keystroke::parse(text).expect(text)
    }

    #[test]
    fn a_press_is_written_the_same_way_a_binding_is() {
        assert_eq!(shortcut_for(&press("ctrl-s")).as_deref(), Some("Ctrl+S"));
        assert_eq!(
            shortcut_for(&press("alt-shift-right")).as_deref(),
            Some("Alt+Shift+Right")
        );
        assert_eq!(shortcut_for(&press("f2")).as_deref(), Some("F2"));
        assert_eq!(shortcut_for(&press("pageup")).as_deref(), Some("PageUp"));
    }

    #[test]
    fn shifted_punctuation_is_named_the_same_on_every_platform() {
        // Linux folds Shift into the character; Windows and macOS keep it.
        for press_text in ["alt-_", "alt-shift--", "alt-shift-subtract"] {
            assert_eq!(shortcut_for(&press(press_text)).as_deref(), Some("Alt+Shift+Minus"), "{press_text}");
        }
        for press_text in ["alt-+", "alt-shift-=", "alt-shift-add"] {
            assert_eq!(shortcut_for(&press(press_text)).as_deref(), Some("Alt+Shift+Plus"), "{press_text}");
        }
        for press_text in ["alt-*", "alt-shift-8", "alt-shift-multiply"] {
            assert_eq!(shortcut_for(&press(press_text)).as_deref(), Some("Alt+Shift+Asterisk"), "{press_text}");
        }
        assert_eq!(shortcut_for(&press("ctrl--")).as_deref(), Some("Ctrl+Minus"));
        assert_eq!(shortcut_for(&press("ctrl-=")).as_deref(), Some("Ctrl+Equal"));
    }

    #[test]
    fn every_name_a_press_is_recorded_as_can_be_installed() {
        for press_text in ["alt-_", "alt-+", "alt-*", "ctrl--", "ctrl-=", "alt-shift-right", "f2", "ctrl-,"] {
            let binding = shortcut_for(&press(press_text)).expect(press_text);
            let spellings = gpui_spellings(&binding);
            assert!(!spellings.is_empty(), "{binding} cannot be installed");
            for spelled in spellings {
                let spelled: &'static str = spelled.replace("secondary-", "ctrl-").leak();
                Keystroke::parse(spelled).unwrap_or_else(|_| panic!("{binding}: {spelled}"));
            }
        }
    }

    #[test]
    fn holding_a_modifier_on_its_own_is_not_a_shortcut() {
        // Otherwise reaching for Ctrl would be recorded as a binding.
        assert_eq!(shortcut_for(&press("ctrl")), None);
        assert_eq!(shortcut_for(&press("shift")), None);

        // The command key. On macOS Cmd is what a planner presses; everywhere
        // else it is the desktop's own key and means nothing here.
        let meta = shortcut_for(&press("cmd-s"));
        if cfg!(target_os = "macos") {
            assert_eq!(meta.as_deref(), Some("Ctrl+S"), "Cmd+S has to be a shortcut on macOS");
        } else {
            assert_eq!(meta.as_deref(), Some("S"), "the Super key is not an accelerator here");
        }
    }

    /// A command list of the shape an application has, for driving the real
    /// install path with simulated key presses.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Probe {
        Indent,
        Outdent,
        MoveUp,
        MoveDown,
        Save,
    }

    impl Command for Probe {
        const ALL: &'static [Probe] = &[Probe::Indent, Probe::Outdent, Probe::MoveUp, Probe::MoveDown, Probe::Save];

        fn key(self) -> &'static str {
            match self {
                Probe::Indent => "indent",
                Probe::Outdent => "outdent",
                Probe::MoveUp => "move_up",
                Probe::MoveDown => "move_down",
                Probe::Save => "save",
            }
        }

        fn default_binding(self) -> Option<&'static str> {
            Some(match self {
                Probe::Indent => "Alt+Shift+Right",
                Probe::Outdent => "Alt+Shift+Left",
                Probe::MoveUp => "Alt+Shift+Up",
                Probe::MoveDown => "Alt+Shift+Down",
                Probe::Save => "Ctrl+S",
            })
        }
    }

    #[derive(Clone, PartialEq, gpui::Action)]
    #[action(namespace = keymap_probe, no_json)]
    struct Ran(Probe);

    struct Root {
        focus: gpui::FocusHandle,
        ran: Vec<Probe>,
    }

    impl gpui::Render for Root {
        fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::prelude::*;
            gpui::div()
                .key_context(CONTEXT)
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, Ran(probe): &Ran, _, _| this.ran.push(*probe)))
                .size_full()
        }
    }

    #[gpui::test]
    fn alt_shift_arrows_reach_the_command_they_are_bound_to(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| install(&Keymap::<Probe>::default(), Vec::new, |probe| Box::new(Ran(probe)), cx));
        let (root, cx) = cx.add_window_view(|_, cx| Root { focus: cx.focus_handle(), ran: Vec::new() });
        cx.update(|window, cx| window.focus(&root.read(cx).focus.clone(), cx));
        cx.simulate_keystrokes("alt-shift-right alt-shift-left alt-shift-up alt-shift-down ctrl-s");
        cx.run_until_parked();
        assert_eq!(
            root.read_with(cx, |root, _| root.ran.clone()),
            vec![Probe::Indent, Probe::Outdent, Probe::MoveUp, Probe::MoveDown, Probe::Save]
        );
    }
}
