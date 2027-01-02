//! 左手で左端のボタンを押したまま、もう片方の手のペンで描けるようにする。
//! egui のポインタは1つだけで、eframe は最初に触れた指をそれに当てるので、左手が先に触れるとペンが効かない。
//! 左端に触れている間は、その指を egui に見せず、残りのタッチからポインタを作り直す

use crate::keys;
use eframe::egui;
use egui::{Event, PointerButton, Pos2, Rect, TouchId, TouchPhase};
use keymap::QuickKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuickTarget {
    Key(QuickKey),
    BrushSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Touch(TouchId),
    Pointer,
}

#[derive(Clone, Copy, Debug)]
struct Contact {
    source: Source,
    target: Option<QuickTarget>,
    pos: Pos2,
}

pub(crate) struct QuickInput {
    area: Rect,
    targets: Vec<(QuickTarget, Rect)>,
    contacts: Vec<Contact>,
    changes: Vec<(QuickTarget, bool)>,
    drawing_touch: Option<TouchId>,
    drives_pointer: bool,
    raised: f32,
}

impl Default for QuickInput {
    fn default() -> Self {
        Self {
            area: Rect::NOTHING,
            targets: Vec::new(),
            contacts: Vec::new(),
            changes: Vec::new(),
            drawing_touch: None,
            drives_pointer: false,
            raised: 0.0,
        }
    }
}

impl egui::Plugin for QuickInput {
    fn debug_name(&self) -> &'static str {
        "quick_input"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.route(&mut input.events);
        if let Some((touching, pointer_down)) = pressing_page() {
            self.lift_all_but(&touching, pointer_down);
        }
        let changes = std::mem::take(&mut self.changes);
        if changes.iter().any(|(_, down)| *down) {
            // 名前の欄に文字を入れた後だと、押したキーが文字の入力として扱われる
            ctx.memory_mut(egui::Memory::stop_text_input);
        }
        if self.holds(QuickTarget::Key(QuickKey::Shift)) {
            keys::add_shift(input);
        }
        for (target, down) in changes {
            if let QuickTarget::Key(key) = target {
                keys::type_quick_key(input, key, down);
            }
        }
    }
}

/// 左端の押下は egui に見せないので、eframe は、ページの外で離したことを egui に伝えない
fn pressing_page() -> Option<(Vec<TouchId>, bool)> {
    #[cfg(target_arch = "wasm32")]
    return Some((
        crate::input::web_press::touching(),
        crate::input::web_press::pointer_down(),
    ));
    #[cfg(not(target_arch = "wasm32"))]
    None
}

impl QuickInput {
    pub(crate) fn place(&mut self, area: Rect, targets: Vec<(QuickTarget, Rect)>) {
        self.area = area;
        self.targets = targets;
    }

    pub(crate) fn remove(&mut self) {
        self.place(Rect::NOTHING, Vec::new());
    }

    pub(crate) fn holds(&self, target: QuickTarget) -> bool {
        self.contacts.iter().any(|c| c.target == Some(target))
    }

    /// 「ブラシサイズ」に触れた指が、前に呼んでから上へ動いた長さ
    pub(crate) fn take_raised(&mut self) -> f32 {
        std::mem::take(&mut self.raised)
    }

    fn target_at(&self, pos: Pos2) -> Option<QuickTarget> {
        self.targets
            .iter()
            .find(|(_, rect)| rect.contains(pos))
            .map(|(target, _)| *target)
    }

    fn starts_here(&self, event: &Event) -> bool {
        let (Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            ..
        }
        | Event::Touch {
            pos,
            phase: TouchPhase::Start,
            ..
        }) = event
        else {
            return false;
        };
        self.area.contains(*pos)
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "ポインタとタッチのほかは egui にそのまま渡す"
    )]
    fn route(&mut self, events: &mut Vec<Event>) {
        let involved = !self.contacts.is_empty()
            || self.drives_pointer
            || events.iter().any(|e| self.starts_here(e));
        if !involved {
            for event in events.iter() {
                self.follow_drawing_touch(event);
            }
            return;
        }
        for event in std::mem::take(events) {
            match event {
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    ..
                } => {
                    if !pressed {
                        self.lift(Source::Pointer);
                    } else if self.area.contains(pos) {
                        self.press_with_pointer(pos);
                    }
                }
                Event::PointerMoved(pos) => {
                    self.drag(Source::Pointer, pos);
                }
                Event::PointerGone => {}
                Event::Touch { id, phase, pos, .. } => {
                    if !self.touch(id, phase, pos) {
                        self.emulate_pointer(events, id, phase, pos);
                        self.follow_drawing_touch(&event);
                        events.push(event);
                    }
                }
                Event::WindowFocused(false) => {
                    self.lift_where(|_| true);
                    events.push(event);
                }
                other => events.push(other),
            }
        }
        self.drives_pointer = self.drawing_touch.is_some();
    }

    fn follow_drawing_touch(&mut self, event: &Event) {
        let Event::Touch { id, phase, .. } = event else {
            return;
        };
        match phase {
            TouchPhase::Start => {
                self.drawing_touch.get_or_insert(*id);
            }
            TouchPhase::Move => {}
            TouchPhase::End | TouchPhase::Cancel => {
                self.drawing_touch.take_if(|t| t == id);
            }
        }
    }

    fn emulate_pointer(&self, events: &mut Vec<Event>, id: TouchId, phase: TouchPhase, pos: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match phase {
            TouchPhase::Start if self.drawing_touch.is_none() => events.push(button(true)),
            _ if self.drawing_touch != Some(id) => {}
            TouchPhase::Start => {}
            TouchPhase::Move => events.push(Event::PointerMoved(pos)),
            TouchPhase::End | TouchPhase::Cancel => {
                events.extend([button(false), Event::PointerGone]);
            }
        }
    }

    /// 左端に触れた指なら true
    fn touch(&mut self, id: TouchId, phase: TouchPhase, pos: Pos2) -> bool {
        let source = Source::Touch(id);
        match phase {
            TouchPhase::Start => {
                let here = self.area.contains(pos);
                if here {
                    self.take_over_pointer_or_press(source, pos);
                }
                here
            }
            TouchPhase::Move => self.drag(source, pos),
            TouchPhase::End | TouchPhase::Cancel => self.lift(source),
        }
    }

    /// Web 版は、指やペンが増えるたびに、先に触れている指の今の位置でも押下を送ってくる。
    /// 指が隣のボタンへずれていると、触れていないボタンを押したことになるので、指が触れている間はタッチだけを見る
    fn press_with_pointer(&mut self, pos: Pos2) {
        if self.contacts.is_empty() {
            self.press(Source::Pointer, pos);
        }
    }

    /// Web 版では、同じ指が先に pointerdown としても届いている
    fn take_over_pointer_or_press(&mut self, source: Source, pos: Pos2) {
        match self
            .contacts
            .iter_mut()
            .find(|c| c.source == Source::Pointer)
        {
            Some(contact) => contact.source = source,
            None => self.press(source, pos),
        }
    }

    fn press(&mut self, source: Source, pos: Pos2) {
        let target = self.target_at(pos);
        if let Some(target) = target
            && !self.holds(target)
        {
            self.changes.push((target, true));
        }
        self.contacts.push(Contact {
            source,
            target,
            pos,
        });
    }

    fn drag(&mut self, source: Source, pos: Pos2) -> bool {
        let Some(contact) = self.contacts.iter_mut().find(|c| c.source == source) else {
            return false;
        };
        if contact.target == Some(QuickTarget::BrushSize) {
            self.raised += contact.pos.y - pos.y;
        }
        contact.pos = pos;
        true
    }

    fn lift(&mut self, source: Source) -> bool {
        self.lift_where(|s| s == source)
    }

    fn lift_all_but(&mut self, touching: &[TouchId], pointer_down: bool) {
        self.lift_where(|source| match source {
            Source::Touch(id) => !touching.contains(&id),
            Source::Pointer => !pointer_down,
        });
    }

    fn lift_where(&mut self, lifted: impl Fn(Source) -> bool) -> bool {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.contacts)
            .into_iter()
            .partition(|c| lifted(c.source));
        self.contacts = kept;
        for target in gone.iter().filter_map(|c| c.target) {
            if !self.holds(target) {
                self.changes.push((target, false));
            }
        }
        !gone.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finger_lifted_outside_the_page_releases_its_button() {
        let shift = QuickTarget::Key(QuickKey::Shift);
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(50.0, 50.0));
        let mut input = QuickInput::default();
        input.place(rect, vec![(shift, rect)]);
        let finger = TouchId(1);
        input.touch(finger, TouchPhase::Start, rect.center());
        input.lift_all_but(&[finger], false);
        assert!(input.holds(shift));
        input.lift_all_but(&[TouchId(2)], true);
        assert!(!input.holds(shift));
        assert_eq!(input.changes, [(shift, true), (shift, false)]);
    }

    #[test]
    fn mouse_released_outside_the_page_releases_its_button() {
        let shift = QuickTarget::Key(QuickKey::Shift);
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(50.0, 50.0));
        let mut input = QuickInput::default();
        input.place(rect, vec![(shift, rect)]);
        input.press_with_pointer(rect.center());
        input.lift_all_but(&[], true);
        assert!(input.holds(shift));
        input.lift_all_but(&[], false);
        assert!(!input.holds(shift));
    }
}
