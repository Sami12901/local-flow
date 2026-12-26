use crate::ShortcutValidationError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_BINDINGS_PER_ACTION: usize = 4;
pub const MAX_KEYS_PER_COMBO: usize = 3;
pub const DOUBLE_TAP_WINDOW_MS: i64 = 420;
pub const STUCK_MODIFIER_TIMEOUT_MS: u64 = 12_000;

/// Actions bindable to keyboard or mouse shortcuts (matching Wispr Flow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
    PushToTalk,
    HandsFree,
    CommandMode,
    Dismiss,
    PasteLastText,
    CopyLastText,
    OpenMeetingRecorder,
    Polish,
    PolishPrompt1,
    ViewDiff,
    ToggleTranslation,
    /// Dynamic custom transform slot (0..MAX_CUSTOM_TRANSFORMS).
    TransformSlot(u8),
}

impl ShortcutAction {
    /// Returns the custom transform slot index if this action is a `TransformSlot`.
    pub fn custom_slot(self) -> Option<u8> {
        match self {
            Self::TransformSlot(slot) => Some(slot),
            _ => None,
        }
    }
}

/// Events emitted by the shortcut state machine to the orchestrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutEvent {
    StartPushToTalk,
    StopPushToTalk,
    ToggleHandsFree,
    StartCommandMode,
    StopCommandMode,
    CancelActive,
    PasteLastText,
    CopyLastText,
    TriggerNotetaker,
    TriggerPolish,
    TriggerCustomPolish,
    ViewDiff,
    ToggleTranslation,
    TriggerTransformSlot(u8),
}

/// Canonicalize a keyboard/mouse token so left/right modifiers and aliases compare equal.
pub fn canonicalize_key_token(token: &str) -> String {
    let trimmed = token.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "ctrl" | "control" | "lctrl" | "rctrl" | "controlleft" | "controlright" | "leftcontrol"
        | "rightcontrol" => "Control".to_string(),
        "shift" | "lshift" | "rshift" | "shiftleft" | "shiftright" | "leftshift" | "rightshift" => {
            "Shift".to_string()
        }
        "alt" | "option" | "opt" | "lalt" | "ralt" | "altleft" | "altright" | "leftalt"
        | "rightalt" | "altgr" => "Alt".to_string(),
        "super" | "win" | "windows" | "meta" | "cmd" | "command" | "lwin" | "rwin" | "lmeta"
        | "rmeta" | "metaleft" | "metaright" | "superleft" | "superright" | "osleft"
        | "osright" => "Super".to_string(),
        "capslock" | "caps" | "capslk" => "CapsLock".to_string(),
        "esc" | "escape" => "Escape".to_string(),
        "space" | "spacebar" => "Space".to_string(),
        "tab" => "Tab".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "backspace" | "bksp" => "Backspace".to_string(),
        "fn" => "Fn".to_string(),
        "mouse3" => "Mouse3".to_string(),
        "mouse4" => "Mouse4".to_string(),
        "mouse5" => "Mouse5".to_string(),
        _ => {
            if trimmed.len() == 1 {
                let ch = trimmed.chars().next().unwrap();
                if ch.is_ascii_alphabetic() {
                    return format!("Key{}", ch.to_ascii_uppercase());
                }
                if ch.is_ascii_digit() {
                    return format!("Digit{ch}");
                }
                return trimmed.to_string();
            }
            if let Some(rest) = lower.strip_prefix("key") {
                if rest.len() == 1 && rest.chars().all(|c| c.is_ascii_alphabetic()) {
                    return format!("Key{}", rest.to_ascii_uppercase());
                }
            }
            if let Some(rest) = lower.strip_prefix("digit") {
                if rest.len() == 1 && rest.chars().all(|c| c.is_ascii_digit()) {
                    return format!("Digit{rest}");
                }
            }
            if let Some(rest) = lower.strip_prefix('f') {
                if let Ok(n) = rest.parse::<u8>() {
                    if (1..=24).contains(&n) {
                        return format!("F{n}");
                    }
                }
            }
            trimmed.to_string()
        }
    }
}

/// Split a combo string like `"LCtrl+Shift+K"` into canonical key tokens.
pub fn parse_binding_tokens(binding: &str) -> Vec<String> {
    binding
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(canonicalize_key_token)
        .collect()
}

fn is_modifier_token(token: &str) -> bool {
    matches!(token, "Control" | "Alt" | "Shift" | "Super")
}

fn is_function_key(token: &str) -> bool {
    token
        .strip_prefix('F')
        .and_then(|rest| rest.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

fn modifier_rank(token: &str) -> u8 {
    match token {
        "Control" => 0,
        "Alt" => 1,
        "Shift" => 2,
        "Super" => 3,
        _ => 4,
    }
}

fn display_token(token: &str) -> String {
    if let Some(rest) = token.strip_prefix("Key") {
        if rest.len() == 1 {
            return rest.to_string();
        }
    }
    if let Some(rest) = token.strip_prefix("Digit") {
        if rest.len() == 1 {
            return rest.to_string();
        }
    }
    match token {
        "Control" => "Ctrl".to_string(),
        "Super" => "Win".to_string(),
        "Escape" => "Esc".to_string(),
        other => other.to_string(),
    }
}

/// Order canonical tokens (modifiers first) and render a clean display binding string.
pub fn format_binding_label(tokens: &[String]) -> String {
    let mut ordered = tokens.to_vec();
    ordered.sort_by_key(|t| (modifier_rank(t), t.clone()));
    ordered
        .into_iter()
        .map(|t| display_token(&t))
        .collect::<Vec<_>>()
        .join("+")
}

/// Validate and canonicalize a global shortcut binding string.
pub fn validate_shortcut_binding(
    action: ShortcutAction,
    binding: &str,
) -> std::result::Result<String, ShortcutValidationError> {
    let trimmed = binding.trim();
    if trimmed.is_empty() {
        return Err(ShortcutValidationError::Empty);
    }

    let raw_parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
    if raw_parts.iter().any(|p| p.is_empty()) {
        return Err(ShortcutValidationError::InvalidKey(trimmed.to_string()));
    }
    let has_raw_cmd = raw_parts
        .iter()
        .any(|p| p.eq_ignore_ascii_case("cmd") || p.eq_ignore_ascii_case("command"));

    let mut tokens = Vec::with_capacity(raw_parts.len());
    let mut seen = HashSet::new();
    for part in raw_parts {
        if part.chars().any(char::is_whitespace) {
            return Err(ShortcutValidationError::InvalidKey(part.to_string()));
        }
        let canon = canonicalize_key_token(part);
        if !seen.insert(canon.clone()) {
            return Err(ShortcutValidationError::DuplicateKey);
        }
        tokens.push(canon);
    }

    if tokens.len() > MAX_KEYS_PER_COMBO {
        return Err(ShortcutValidationError::TooManyKeys(MAX_KEYS_PER_COMBO));
    }

    if tokens.len() == 1 {
        let single = &tokens[0];
        let allowed_standalone = match single.as_str() {
            "CapsLock" => matches!(
                action,
                ShortcutAction::PushToTalk | ShortcutAction::HandsFree
            ),
            "Escape" => action == ShortcutAction::Dismiss,
            "Fn" | "Mouse3" | "Mouse4" | "Mouse5" => true,
            other => is_function_key(other),
        };
        if !allowed_standalone {
            return Err(ShortcutValidationError::StandaloneKeyNotAllowed(
                display_token(single),
            ));
        }
    }

    let label = format_binding_label(&tokens);

    // Reject macOS Cmd+... shortcuts explicitly to avoid overriding core system shortcuts.
    if has_raw_cmd && tokens.len() >= 2 && tokens.iter().any(|t| !is_modifier_token(t)) {
        return Err(ShortcutValidationError::OsReserved(label));
    }

    // OS-reserved 2-key combos (exact canonical match).
    if tokens.len() == 2 {
        let has = |k: &str| tokens.iter().any(|t| t == k);
        let is_ctrl_reserved = has("Control")
            && [
                "KeyC", "KeyV", "KeyX", "KeyZ", "KeyY", "KeyA", "KeyF", "KeyS", "KeyP", "KeyW",
                "KeyN", "KeyT",
            ]
            .iter()
            .any(|k| has(k));
        let is_alt_reserved = has("Alt") && (has("Tab") || has("F4"));
        let is_win_reserved = has("Super")
            && [
                "KeyL", "KeyE", "KeyR", "KeyD", "Tab", "KeyI", "KeyS", "KeyX", "KeyP", "KeyQ",
            ]
            .iter()
            .any(|k| has(k));
        if is_ctrl_reserved || is_alt_reserved || is_win_reserved {
            return Err(ShortcutValidationError::OsReserved(label));
        }
    }

    Ok(label)
}

/// Detect cross-action binding collisions and dangerous HandsFree-subset-of-PTT overlaps.
pub fn detect_shortcut_conflicts(entries: &[crate::ShortcutEntry]) -> Vec<String> {
    let mut warnings = Vec::new();
    let mut seen: Vec<(ShortcutAction, HashSet<String>, String)> = Vec::new();

    let mut ptt_combos: Vec<(HashSet<String>, String)> = Vec::new();
    let mut hf_combos: Vec<(HashSet<String>, String)> = Vec::new();

    for entry in entries {
        let all_labels = entry.all_bindings();
        let all_combos = entry.all_key_combos();
        for (idx, combo) in all_combos.into_iter().enumerate() {
            let canon_vec: Vec<String> = combo
                .into_iter()
                .map(|k| canonicalize_key_token(&k))
                .collect();
            let set: HashSet<String> = canon_vec.iter().cloned().collect();
            if set.is_empty() {
                continue;
            }
            let label = all_labels
                .get(idx)
                .cloned()
                .unwrap_or_else(|| format_binding_label(&canon_vec));

            if entry.action == ShortcutAction::PushToTalk {
                ptt_combos.push((set.clone(), label.clone()));
            } else if entry.action == ShortcutAction::HandsFree {
                hf_combos.push((set.clone(), label.clone()));
            }

            if let Some((other_action, _, _)) = seen
                .iter()
                .find(|(act, prev_set, _)| *act != entry.action && *prev_set == set)
            {
                warnings.push(format!(
                    "Conflict: '{label}' is assigned to both {:?} and {:?}",
                    other_action, entry.action
                ));
            }
            seen.push((entry.action, set, label));
        }
    }

    for (hf_set, hf_label) in &hf_combos {
        for (ptt_set, ptt_label) in &ptt_combos {
            if !hf_set.is_empty() && hf_set.is_subset(ptt_set) && hf_set != ptt_set {
                warnings.push(format!(
                    "Warning: HandsFree binding '{hf_label}' is a subset of PushToTalk binding '{ptt_label}' and will trigger before PushToTalk"
                ));
            }
        }
    }

    warnings
}

/// Pure deterministic state machine supporting:
/// - Push-to-Talk hold/release (up to 4 bindings per action)
/// - Double-tap Push-to-Talk (release-to-press within 420ms) -> Hands-Free lock
/// - Triple-tap Push-to-Talk -> Start/Open Notetaker (when enabled)
/// - Escape -> Cancel
/// - Dedicated chord combos (e.g. Ctrl+Win+Space, Alt+Shift+Z, Alt+1, custom TransformSlot)
#[derive(Debug)]
pub struct ShortcutStateMachine {
    bindings: Vec<(ShortcutAction, HashSet<String>)>,
    pressed_keys: HashSet<String>,
    active_ptt: bool,
    ptt_chord_down: bool,
    hands_free_locked: bool,
    active_command: bool,
    last_ptt_release_ms: Option<i64>,
    ptt_tap_count: u8,
    triple_tap_notetaker_enabled: bool,
    last_activity_ms: Option<u64>,
}

impl ShortcutStateMachine {
    pub fn new(entries: &[crate::ShortcutEntry], triple_tap_notetaker_enabled: bool) -> Self {
        let mut sm = Self {
            bindings: Vec::new(),
            pressed_keys: HashSet::new(),
            active_ptt: false,
            ptt_chord_down: false,
            hands_free_locked: false,
            active_command: false,
            last_ptt_release_ms: None,
            ptt_tap_count: 0,
            triple_tap_notetaker_enabled,
            last_activity_ms: None,
        };
        sm.update_all_bindings(entries, triple_tap_notetaker_enabled);
        sm
    }

    pub fn update_bindings(&mut self, entries: &[crate::ShortcutEntry], triple_tap: bool) {
        self.update_all_bindings(entries, triple_tap);
    }

    /// Replace all primary + extra bindings (up to `MAX_BINDINGS_PER_ACTION` per action) and reset pressed keys.
    pub fn update_all_bindings(&mut self, entries: &[crate::ShortcutEntry], triple_tap: bool) {
        let mut bindings = Vec::new();
        for entry in entries {
            for combo in entry
                .all_key_combos()
                .into_iter()
                .take(MAX_BINDINGS_PER_ACTION)
            {
                let set: HashSet<String> = combo
                    .into_iter()
                    .map(|k| canonicalize_key_token(&k))
                    .collect();
                if !set.is_empty() {
                    bindings.push((entry.action, set));
                }
            }
        }
        self.bindings = bindings;
        self.triple_tap_notetaker_enabled = triple_tap;
        self.reset_pressed_keys();
    }

    /// Clear any tracked key-down state (e.g. when rebinding shortcuts or pausing hooks).
    pub fn reset_pressed_keys(&mut self) {
        self.pressed_keys.clear();
        self.active_ptt = false;
        self.ptt_chord_down = false;
        self.hands_free_locked = false;
        self.active_command = false;
        self.last_ptt_release_ms = None;
        self.ptt_tap_count = 0;
        self.last_activity_ms = None;
    }

    /// Clear stuck pressed keys/modifiers if no keyboard event arrived within `timeout_ms`.
    pub fn clear_stuck_modifiers_if_stale(&mut self, now_ms: u64, timeout_ms: u64) -> bool {
        if self.pressed_keys.is_empty() {
            return false;
        }
        let stale = self
            .last_activity_ms
            .is_some_and(|prev| now_ms.saturating_sub(prev) >= timeout_ms);
        if stale {
            self.pressed_keys.clear();
            self.active_ptt = false;
            self.ptt_chord_down = false;
            self.active_command = false;
            self.last_ptt_release_ms = None;
            self.ptt_tap_count = 0;
            self.last_activity_ms = None;
            return true;
        }
        false
    }

    pub fn set_hands_free_locked(&mut self, locked: bool) {
        self.hands_free_locked = locked;
    }

    /// Feed a key-down event at `now_ms`.
    pub fn on_key_down(&mut self, key: &str, now_ms: i64) -> Vec<ShortcutEvent> {
        let canon = canonicalize_key_token(key);
        let newly_pressed = self.pressed_keys.insert(canon.clone());
        if now_ms >= 0 {
            self.last_activity_ms = Some(now_ms as u64);
        }
        if !newly_pressed {
            return Vec::new();
        }

        let mut events = Vec::new();

        if !self.is_key_in_action(ShortcutAction::PushToTalk, &canon) {
            self.ptt_tap_count = 0;
            self.last_ptt_release_ms = None;
        }

        if self.matches_subset(ShortcutAction::Dismiss) {
            self.active_ptt = false;
            self.ptt_chord_down = false;
            self.hands_free_locked = false;
            self.active_command = false;
            self.ptt_tap_count = 0;
            self.last_ptt_release_ms = None;
            events.push(ShortcutEvent::CancelActive);
            return events;
        }

        // Longest/most specific chord first (e.g. Ctrl+Win+Space beats Ctrl+Win).
        if self.matches_exact(ShortcutAction::HandsFree) {
            self.active_ptt = false;
            self.ptt_chord_down = false;
            self.hands_free_locked = !self.hands_free_locked;
            events.push(ShortcutEvent::ToggleHandsFree);
            return events;
        }
        if self.matches_exact(ShortcutAction::CommandMode) {
            if !self.active_command {
                self.active_command = true;
                events.push(ShortcutEvent::StartCommandMode);
            }
            return events;
        }
        if self.matches_exact(ShortcutAction::OpenMeetingRecorder) {
            events.push(ShortcutEvent::TriggerNotetaker);
            return events;
        }
        if self.matches_exact(ShortcutAction::PasteLastText) {
            events.push(ShortcutEvent::PasteLastText);
            return events;
        }
        if self.matches_exact(ShortcutAction::CopyLastText) {
            events.push(ShortcutEvent::CopyLastText);
            return events;
        }
        if self.matches_exact(ShortcutAction::Polish) {
            events.push(ShortcutEvent::TriggerPolish);
            return events;
        }
        if self.matches_exact(ShortcutAction::PolishPrompt1) {
            events.push(ShortcutEvent::TriggerCustomPolish);
            return events;
        }
        if self.matches_exact(ShortcutAction::ViewDiff) {
            events.push(ShortcutEvent::ViewDiff);
            return events;
        }
        if self.matches_exact(ShortcutAction::ToggleTranslation) {
            events.push(ShortcutEvent::ToggleTranslation);
            return events;
        }
        if let Some(slot) = self.match_exact_transform_slot() {
            events.push(ShortcutEvent::TriggerTransformSlot(slot));
            return events;
        }

        if self.matches_exact(ShortcutAction::PushToTalk) {
            self.ptt_chord_down = true;
            let within_window = self.ptt_tap_count > 0
                && self
                    .last_ptt_release_ms
                    .is_some_and(|rel| now_ms.saturating_sub(rel) <= DOUBLE_TAP_WINDOW_MS);
            if within_window {
                self.ptt_tap_count = self.ptt_tap_count.saturating_add(1);
            } else {
                self.ptt_tap_count = 1;
            }
            self.last_ptt_release_ms = None;

            if self.ptt_tap_count == 2 {
                self.active_ptt = false;
                self.hands_free_locked = true;
                if !self.triple_tap_notetaker_enabled {
                    self.ptt_tap_count = 0;
                }
                events.push(ShortcutEvent::ToggleHandsFree);
            } else if self.ptt_tap_count >= 3 {
                self.ptt_tap_count = 0;
                if self.triple_tap_notetaker_enabled {
                    self.hands_free_locked = false;
                    events.push(ShortcutEvent::CancelActive);
                    events.push(ShortcutEvent::TriggerNotetaker);
                } else if self.hands_free_locked {
                    self.hands_free_locked = false;
                    events.push(ShortcutEvent::ToggleHandsFree);
                } else if !self.active_ptt {
                    self.active_ptt = true;
                    events.push(ShortcutEvent::StartPushToTalk);
                }
            } else if self.hands_free_locked {
                self.hands_free_locked = false;
                events.push(ShortcutEvent::ToggleHandsFree);
            } else if !self.active_ptt {
                self.active_ptt = true;
                events.push(ShortcutEvent::StartPushToTalk);
            }
        }

        events
    }

    /// Feed a key-up event at `now_ms`.
    pub fn on_key_up(&mut self, key: &str, now_ms: i64) -> Vec<ShortcutEvent> {
        let canon = canonicalize_key_token(key);
        self.pressed_keys.remove(&canon);
        if now_ms >= 0 {
            self.last_activity_ms = Some(now_ms as u64);
        }
        let mut events = Vec::new();

        if self.ptt_chord_down && !self.matches_subset(ShortcutAction::PushToTalk) {
            self.ptt_chord_down = false;
            self.last_ptt_release_ms = Some(now_ms);
        }

        if self.active_ptt && !self.matches_subset(ShortcutAction::PushToTalk) {
            self.active_ptt = false;
            if !self.hands_free_locked {
                events.push(ShortcutEvent::StopPushToTalk);
            }
        }

        if self.active_command && !self.matches_subset(ShortcutAction::CommandMode) {
            self.active_command = false;
            events.push(ShortcutEvent::StopCommandMode);
        }

        events
    }

    fn is_key_in_action(&self, action: ShortcutAction, key: &str) -> bool {
        self.bindings
            .iter()
            .any(|(a, keys)| *a == action && keys.contains(key))
    }

    fn match_exact_transform_slot(&self) -> Option<u8> {
        self.bindings.iter().find_map(|(a, keys)| match a {
            ShortcutAction::TransformSlot(slot)
                if !keys.is_empty() && *keys == self.pressed_keys =>
            {
                Some(*slot)
            }
            _ => None,
        })
    }

    fn matches_exact(&self, action: ShortcutAction) -> bool {
        self.bindings
            .iter()
            .any(|(a, keys)| *a == action && !keys.is_empty() && *keys == self.pressed_keys)
    }

    fn matches_subset(&self, action: ShortcutAction) -> bool {
        self.bindings
            .iter()
            .any(|(a, keys)| *a == action && !keys.is_empty() && keys.is_subset(&self.pressed_keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{default_shortcuts, ShortcutEntry};

    #[test]
    fn ptt_hold_and_release() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        let ev1 = sm.on_key_down("Control", 1000);
        assert!(ev1.is_empty());
        let ev2 = sm.on_key_down("Super", 1050);
        assert_eq!(ev2, vec![ShortcutEvent::StartPushToTalk]);
        let ev3 = sm.on_key_up("Super", 1800);
        assert_eq!(ev3, vec![ShortcutEvent::StopPushToTalk]);
    }

    #[test]
    fn double_tap_locks_hands_free_and_triple_tap_opens_notetaker() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        assert_eq!(sm.on_key_down("Control", 100), Vec::<ShortcutEvent>::new());
        assert_eq!(
            sm.on_key_down("Super", 110),
            vec![ShortcutEvent::StartPushToTalk]
        );
        sm.on_key_up("Super", 150);
        sm.on_key_up("Control", 160);

        // Second tap within 420ms release-to-press -> Hands-Free
        sm.on_key_down("Control", 300);
        assert_eq!(
            sm.on_key_down("Super", 310),
            vec![ShortcutEvent::ToggleHandsFree]
        );
        // Releasing keys should NOT stop hands-free
        assert!(sm.on_key_up("Super", 340).is_empty());
        sm.on_key_up("Control", 350);

        // Third tap within 420ms release-to-press -> Cancel dictation & Trigger Notetaker
        sm.on_key_down("Control", 500);
        assert_eq!(
            sm.on_key_down("Super", 510),
            vec![ShortcutEvent::CancelActive, ShortcutEvent::TriggerNotetaker]
        );
    }

    #[test]
    fn escape_cancels_active_session() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        sm.on_key_down("Control", 100);
        sm.on_key_down("Super", 110);
        let ev = sm.on_key_down("Escape", 200);
        assert_eq!(ev, vec![ShortcutEvent::CancelActive]);
    }

    #[test]
    fn update_bindings_replaces_shortcut_and_clears_stale_keys() {
        let mut entries = default_shortcuts();
        if let Some(ptt) = entries
            .iter_mut()
            .find(|e| e.action == ShortcutAction::PushToTalk)
        {
            ptt.keys = vec!["F8".into()];
            ptt.label = "F8".into();
        }
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        // Simulate a stale stuck modifier before rebinding
        sm.on_key_down("Control", 10);
        sm.update_bindings(&entries, true);

        // New single-key F8 Push-to-Talk should immediately fire
        assert_eq!(
            sm.on_key_down("F8", 200),
            vec![ShortcutEvent::StartPushToTalk]
        );
        assert_eq!(sm.on_key_up("F8", 700), vec![ShortcutEvent::StopPushToTalk]);
    }

    #[test]
    fn rapid_ctrl_win_double_tap_stops_ptt_and_locks_hands_free() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        sm.on_key_down("Control", 100);
        assert_eq!(
            sm.on_key_down("Super", 120),
            vec![ShortcutEvent::StartPushToTalk]
        );
        assert_eq!(
            sm.on_key_up("Super", 200),
            vec![ShortcutEvent::StopPushToTalk]
        );
        sm.on_key_up("Control", 210);

        sm.on_key_down("Control", 340);
        assert_eq!(
            sm.on_key_down("Super", 360),
            vec![ShortcutEvent::ToggleHandsFree]
        );
    }

    #[test]
    fn toggle_translation_shortcut_fires_when_assigned() {
        let mut entries = default_shortcuts();
        if let Some(t) = entries
            .iter_mut()
            .find(|e| e.action == ShortcutAction::ToggleTranslation)
        {
            t.keys = vec!["Alt".into(), "KeyT".into()];
            t.label = "Alt+T".into();
        }
        let mut sm = ShortcutStateMachine::new(&entries, true);
        assert!(sm.on_key_down("Alt", 100).is_empty());
        assert_eq!(
            sm.on_key_down("KeyT", 120),
            vec![ShortcutEvent::ToggleTranslation]
        );
    }

    #[test]
    fn validation_canonicalizes_modifiers_and_rejects_reserved_or_standalone() {
        assert_eq!(
            validate_shortcut_binding(ShortcutAction::PushToTalk, "LCtrl+RShift+a"),
            Ok("Ctrl+Shift+A".to_string())
        );
        assert_eq!(
            validate_shortcut_binding(ShortcutAction::PushToTalk, "CapsLock"),
            Ok("CapsLock".to_string())
        );
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "CapsLock"),
            Err(ShortcutValidationError::StandaloneKeyNotAllowed(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "a"),
            Err(ShortcutValidationError::StandaloneKeyNotAllowed(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "5"),
            Err(ShortcutValidationError::StandaloneKeyNotAllowed(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, ";"),
            Err(ShortcutValidationError::StandaloneKeyNotAllowed(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "Ctrl+C"),
            Err(ShortcutValidationError::OsReserved(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "Alt+Tab"),
            Err(ShortcutValidationError::OsReserved(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "Win+L"),
            Err(ShortcutValidationError::OsReserved(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "Cmd+K"),
            Err(ShortcutValidationError::OsReserved(_))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "Ctrl+Alt+Shift+K"),
            Err(ShortcutValidationError::TooManyKeys(3))
        ));
        assert!(matches!(
            validate_shortcut_binding(ShortcutAction::Polish, "Ctrl+LCtrl+K"),
            Err(ShortcutValidationError::DuplicateKey)
        ));
    }

    #[test]
    fn detect_conflicts_flags_duplicates_and_handsfree_subset() {
        let mut entries = default_shortcuts();
        if let Some(hf) = entries
            .iter_mut()
            .find(|e| e.action == ShortcutAction::HandsFree)
        {
            hf.set_bindings(vec!["Ctrl".into()]);
        }
        if let Some(diff) = entries
            .iter_mut()
            .find(|e| e.action == ShortcutAction::ViewDiff)
        {
            diff.extra_bindings = vec!["Alt+1".into()];
        }
        let warnings = detect_shortcut_conflicts(&entries);
        assert!(warnings.iter().any(|w| w.contains("subset")));
        assert!(warnings.iter().any(|w| w.contains("Conflict")));
    }

    #[test]
    fn release_to_press_window_non_ptt_reset_and_triple_tap_disabled() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), false);
        sm.on_key_down("Control", 100);
        sm.on_key_down("Super", 120);
        sm.on_key_up("Super", 450);
        sm.on_key_up("Control", 460);

        // Press again 200ms after release (even though press-to-press is 550ms > 420ms!)
        sm.on_key_down("Control", 650);
        assert_eq!(
            sm.on_key_down("Super", 670),
            vec![ShortcutEvent::ToggleHandsFree]
        );
        sm.on_key_up("Super", 700);
        sm.on_key_up("Control", 710);

        // Third tap with triple_tap disabled must NOT emit TriggerNotetaker
        sm.on_key_down("Control", 800);
        let ev3 = sm.on_key_down("Super", 820);
        assert!(!ev3.contains(&ShortcutEvent::TriggerNotetaker));

        // Non-PTT key resets tap count
        let mut sm2 = ShortcutStateMachine::new(&default_shortcuts(), true);
        sm2.on_key_down("Control", 100);
        sm2.on_key_down("Super", 110);
        sm2.on_key_up("Super", 140);
        sm2.on_key_up("Control", 150);
        sm2.on_key_down("KeyA", 200);
        sm2.on_key_up("KeyA", 220);
        sm2.on_key_down("Control", 300);
        assert_eq!(
            sm2.on_key_down("Super", 310),
            vec![ShortcutEvent::StartPushToTalk]
        );
    }

    #[test]
    fn extra_bindings_transform_slot_and_stuck_modifier_watchdog() {
        let mut entries = default_shortcuts();
        entries.push(ShortcutEntry {
            action: ShortcutAction::TransformSlot(2),
            label: "Alt+3".into(),
            keys: vec!["Alt".into(), "Digit3".into()],
            extra_bindings: vec!["Alt+Shift+3".into()],
        });
        let mut sm = ShortcutStateMachine::new(&entries, true);

        // Left/Right modifier canonicalization matches Alt+Shift+3 extra binding
        sm.on_key_down("AltLeft", 100);
        sm.on_key_down("ShiftRight", 110);
        assert_eq!(
            sm.on_key_down("3", 120),
            vec![ShortcutEvent::TriggerTransformSlot(2)]
        );
        sm.on_key_up("3", 140);
        sm.on_key_up("ShiftRight", 150);
        // Simulate lost AltLeft key-up event
        assert!(!sm.clear_stuck_modifiers_if_stale(5_000, STUCK_MODIFIER_TIMEOUT_MS));
        assert!(sm.clear_stuck_modifiers_if_stale(12_500, STUCK_MODIFIER_TIMEOUT_MS));
        // Now fresh Alt+3 fires cleanly
        sm.on_key_down("Alt", 13_000);
        assert_eq!(
            sm.on_key_down("Digit3", 13_020),
            vec![ShortcutEvent::TriggerTransformSlot(2)]
        );
    }
}
