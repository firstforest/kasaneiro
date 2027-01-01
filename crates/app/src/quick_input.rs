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
        let before = self.held();
        self.route(&mut input.events);
        let after = self.held();
        if after.iter().any(|t| !before.contains(t)) {
            // 名前の欄に文字を入れた後だと、押したキーが文字の入力として扱われる
            ctx.memory_mut(egui::Memory::stop_text_input);
        }
        if after.contains(&QuickTarget::Key(QuickKey::Shift)) {
            keys::add_shift(input);
        }
        for (targets, others, down) in [(&before, &after, false), (&after, &before, true)] {
            for target in targets.iter().filter(|t| !others.contains(t)) {
                if let QuickTarget::Key(key) = target {
                    keys::type_quick_key(input, *key, down);
                }
            }
        }
    }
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

    fn held(&self) -> Vec<QuickTarget> {
        self.contacts.iter().filter_map(|c| c.target).collect()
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
                    self.contacts.clear();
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
                    // Web 版では、同じ指が先に pointerdown としても届いている
                    self.lift(Source::Pointer);
                    self.press(source, pos);
                }
                here
            }
            TouchPhase::Move => self.drag(source, pos),
            TouchPhase::End | TouchPhase::Cancel => self.lift(source),
        }
    }

    /// Web 版は、指やペンが増えるたびに、先に触れている指の位置でも押下を送ってくる
    fn press_with_pointer(&mut self, pos: Pos2) {
        let target = self.target_at(pos);
        if !self.contacts.iter().any(|c| c.target == target) {
            self.press(Source::Pointer, pos);
        }
    }

    fn press(&mut self, source: Source, pos: Pos2) {
        self.contacts.push(Contact {
            source,
            target: self.target_at(pos),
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
        let before = self.contacts.len();
        self.contacts.retain(|c| c.source != source);
        self.contacts.len() < before
    }
}
