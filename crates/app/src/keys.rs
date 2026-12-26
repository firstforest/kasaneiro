use eframe::egui;
use keymap::{Action, Input, Mods};

fn mods(m: egui::Modifiers) -> Mods {
    Mods {
        ctrl: m.command,
        shift: m.shift,
        alt: m.alt,
    }
}

fn key(name: &str) -> egui::Key {
    egui::Key::from_name(name)
        .unwrap_or_else(|| panic!("keymap のキー名 {name} を egui が知らない"))
}

pub(crate) fn pressed(i: &egui::InputState, action: Action) -> bool {
    let m = mods(i.modifiers);
    keymap::binding(action)
        .chords
        .iter()
        .any(|c| match c.input {
            Input::Press(k) => i.key_pressed(key(k)) && c.accepts(m),
            Input::Hold(_) | Input::Mouse(_) => false,
        })
}

pub(crate) fn held(i: &egui::InputState, action: Action) -> bool {
    let m = mods(i.modifiers);
    keymap::binding(action)
        .chords
        .iter()
        .any(|c| match c.input {
            Input::Hold(k) => i.key_down(key(k)) && c.accepts(m),
            Input::Press(_) | Input::Mouse(_) => false,
        })
}

pub(crate) fn pressed_once(i: &egui::InputState, action: Action) -> bool {
    pressed(i, action)
        && i.events.iter().any(|e| {
            matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, .. }
                if keymap::binding(action).chords.iter().any(
                    |c| matches!(c.input, Input::Press(name) if key(name) == *k)))
        })
}

pub(crate) fn held_chord(i: &egui::InputState, action: Action) -> Option<usize> {
    let m = mods(i.modifiers);
    keymap::binding(action)
        .chords
        .iter()
        .position(|c| matches!(c.input, Input::Hold(k) if i.key_down(key(k)) && c.accepts(m)))
}

pub(crate) fn mouse_mods(m: egui::Modifiers, action: Action) -> bool {
    keymap::binding(action)
        .chords
        .iter()
        .any(|c| matches!(c.input, Input::Mouse(_)) && c.accepts(mods(m)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_name_is_known_to_egui() {
        for section in keymap::SECTIONS {
            for binding in section.bindings {
                for chord in binding.chords {
                    if let Input::Press(k) | Input::Hold(k) = chord.input {
                        assert!(egui::Key::from_name(k).is_some(), "{k}");
                    }
                }
            }
        }
    }
}
