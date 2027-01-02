//! 筆圧は Windows Ink → winit → egui の Touch{force} で届く。octotablet は Windows でデッドロックする既知バグがあり不採用:
//! https://github.com/Fuzzyzilla/octotablet/issues/18
//! egui-winit は Touch からマウスもエミュレートするので、二重ストロークを防ぐためペン接地中は MouseSource を無視する。
//! Web 版の eframe と macOS の winit はペンをマウスとして渡し筆圧を捨てるので、`web_pen` / `mac_pen` が筆圧だけを拾う

use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerPhase {
    Down,
    Move,
    Up,
}

/// 座標は egui のポイント(ウィンドウ論理ピクセル)
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointerEvent {
    pub phase: PointerPhase,
    pub pos: egui::Pos2,
    pub pressure: f32,
}

pub(crate) trait PointerSource {
    fn poll(&mut self, canvas: &egui::Response) -> Vec<PointerEvent>;

    fn is_active(&self) -> bool;
}

pub(crate) fn mouse_pen_pressure() -> Option<f32> {
    #[cfg(target_arch = "wasm32")]
    return web_pen::pressure();
    #[cfg(target_os = "macos")]
    return mac_pen::pressure();
    #[cfg(not(any(target_arch = "wasm32", target_os = "macos")))]
    None
}

#[derive(Default)]
pub(crate) struct MouseSource;

impl PointerSource for MouseSource {
    fn poll(&mut self, canvas: &egui::Response) -> Vec<PointerEvent> {
        let mut events = Vec::new();
        let Some(pos) = canvas.interact_pointer_pos() else {
            return events;
        };
        let pressure = mouse_pen_pressure().unwrap_or(1.0);
        if canvas.drag_started() {
            events.push(PointerEvent {
                phase: PointerPhase::Down,
                pos,
                pressure,
            });
        } else if canvas.dragged() {
            events.push(PointerEvent {
                phase: PointerPhase::Move,
                pos,
                pressure,
            });
        }
        if canvas.drag_stopped() {
            events.push(PointerEvent {
                phase: PointerPhase::Up,
                pos,
                pressure,
            });
        }
        events
    }

    fn is_active(&self) -> bool {
        true
    }
}

/// パーム対策を兼ねて、最初に接地した1本だけを追跡する
#[derive(Default)]
pub(crate) struct PenSource {
    active_id: Option<egui::TouchId>,
    last_pressure: Option<f32>,
    bundle_prev: Option<f32>,
}

impl PenSource {
    pub(crate) fn last_pressure(&self) -> Option<f32> {
        self.last_pressure
    }
}

impl PointerSource for PenSource {
    fn poll(&mut self, canvas: &egui::Response) -> Vec<PointerEvent> {
        let mut out = Vec::new();
        // input のロック中に layer_id_at(memory のロック)を呼ばないよう、先に取り出す
        let touches: Vec<egui::Event> = canvas.ctx.input(|input| {
            input
                .events
                .iter()
                .filter(|e| matches!(e, egui::Event::Touch { .. }))
                .cloned()
                .collect()
        });
        for event in &touches {
            let egui::Event::Touch {
                id,
                phase,
                pos,
                force,
                ..
            } = *event
            else {
                continue;
            };
            // winit(Windows)は筆圧 0 を None で送る。1.0 と読むと筆入れ・筆抜きが最大の太さで丸く膨らむ
            let tracked = self.active_id == Some(id);
            let pressure = force.unwrap_or(0.0);
            match phase {
                egui::TouchPhase::Start => {
                    // 生 Touch はウィジェットの重なりを見ないので、モーダル・ポップアップの裏に描かないよう最前面のレイヤーを確かめる
                    let on_canvas = canvas.ctx.layer_id_at(pos) == Some(canvas.layer_id)
                        && canvas.interact_rect.contains(pos);
                    if self.active_id.is_none() && on_canvas {
                        self.active_id = Some(id);
                        self.last_pressure = Some(pressure);
                        out.push(PointerEvent {
                            phase: PointerPhase::Down,
                            pos,
                            pressure,
                        });
                    }
                }
                egui::TouchPhase::Move => {
                    if tracked {
                        self.last_pressure = Some(pressure);
                        out.push(PointerEvent {
                            phase: PointerPhase::Move,
                            pos,
                            pressure,
                        });
                    }
                }
                egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                    if tracked {
                        self.active_id = None;
                        self.last_pressure = None;
                        out.push(PointerEvent {
                            phase: PointerPhase::Up,
                            pos,
                            pressure,
                        });
                    }
                }
            }
        }
        spread_bundles(&mut out, &mut self.bundle_prev);
        out
    }

    fn is_active(&self) -> bool {
        self.active_id.is_some()
    }
}

/// winit(Windows)は1メッセージにまとまった過去の位置すべてに受け取った時点の筆圧を付けるので、太さが階段状に変わる。
/// 同じ筆圧の Move の連続を1つのまとまりとみなし、直前のまとまりの筆圧から線形に割り振る
fn spread_bundles(events: &mut [PointerEvent], prev: &mut Option<f32>) {
    let mut i = 0;
    while i < events.len() {
        match events[i].phase {
            PointerPhase::Down => {
                *prev = Some(events[i].pressure);
                i += 1;
            }
            PointerPhase::Up => {
                *prev = None;
                i += 1;
            }
            PointerPhase::Move => {
                let raw = events[i].pressure;
                let mut j = i + 1;
                while j < events.len()
                    && events[j].phase == PointerPhase::Move
                    && events[j].pressure == raw
                {
                    j += 1;
                }
                if let Some(from) = *prev {
                    let n = (j - i) as f32;
                    for (k, ev) in events[i..j].iter_mut().enumerate() {
                        ev.pressure = from + (raw - from) * (k + 1) as f32 / n;
                    }
                }
                *prev = Some(raw);
                i = j;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(phase: PointerPhase, pressure: f32) -> PointerEvent {
        PointerEvent {
            phase,
            pos: egui::Pos2::ZERO,
            pressure,
        }
    }

    fn pressures(events: &[PointerEvent]) -> Vec<f32> {
        events.iter().map(|e| e.pressure).collect()
    }

    #[test]
    fn bundle_ramps_from_previous_pressure() {
        let mut prev = None;
        let mut a = vec![ev(PointerPhase::Down, 0.2), ev(PointerPhase::Move, 0.2)];
        spread_bundles(&mut a, &mut prev);
        assert_eq!(pressures(&a), vec![0.2, 0.2]);
        let mut b = vec![ev(PointerPhase::Move, 0.6); 4];
        spread_bundles(&mut b, &mut prev);
        for (got, want) in pressures(&b).iter().zip([0.3, 0.4, 0.5, 0.6]) {
            assert!((got - want).abs() < 1e-6, "{:?}", pressures(&b));
        }
        let mut c = vec![
            ev(PointerPhase::Move, 0.4),
            ev(PointerPhase::Move, 0.4),
            ev(PointerPhase::Move, 0.0),
            ev(PointerPhase::Move, 0.0),
            ev(PointerPhase::Up, 0.0),
        ];
        spread_bundles(&mut c, &mut prev);
        for (got, want) in pressures(&c).iter().zip([0.5, 0.4, 0.2, 0.0, 0.0]) {
            assert!((got - want).abs() < 1e-6, "{:?}", pressures(&c));
        }
        assert_eq!(prev, None);
    }

    #[test]
    fn steady_pressure_is_unchanged() {
        let mut prev = None;
        let mut a = vec![
            ev(PointerPhase::Down, 0.5),
            ev(PointerPhase::Move, 0.5),
            ev(PointerPhase::Move, 0.5),
        ];
        spread_bundles(&mut a, &mut prev);
        assert_eq!(pressures(&a), vec![0.5, 0.5, 0.5]);
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web_pen {
    use eframe::wasm_bindgen::{JsCast, closure::Closure};
    use eframe::web_sys;
    use std::cell::Cell;

    thread_local! {
        static PRESSURE: Cell<Option<f32>> = const { Cell::new(None) };
    }

    pub fn pressure() -> Option<f32> {
        PRESSURE.with(Cell::get)
    }

    pub fn install(canvas: &web_sys::HtmlCanvasElement) {
        let listener =
            Closure::<dyn FnMut(web_sys::PointerEvent)>::new(|event: web_sys::PointerEvent| {
                let pen = event.pointer_type() == "pen";
                PRESSURE.with(|p| p.set(pen.then(|| event.pressure())));
            });
        for name in ["pointerdown", "pointermove"] {
            // capture 段で受けて、eframe のリスナーより先に値を入れておく
            let _ = canvas.add_event_listener_with_callback_and_bool(
                name,
                listener.as_ref().unchecked_ref(),
                true,
            );
        }
        listener.forget();
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web_press {
    use eframe::egui::TouchId;
    use eframe::wasm_bindgen::{JsCast, closure::Closure, convert::FromWasmAbi};
    use eframe::web_sys;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static TOUCHING: RefCell<Vec<TouchId>> = const { RefCell::new(Vec::new()) };
        static POINTER_DOWN: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn touching() -> Vec<TouchId> {
        TOUCHING.with_borrow(Clone::clone)
    }

    pub(crate) fn pointer_down() -> bool {
        POINTER_DOWN.get()
    }

    pub fn install(window: &web_sys::Window) {
        listen(
            window,
            &["touchstart", "touchend", "touchcancel"],
            |event: web_sys::TouchEvent| {
                let touches = event.touches();
                let ids = (0..touches.length())
                    .filter_map(|i| touches.get(i))
                    .map(|touch| TouchId::from(touch.identifier()))
                    .collect();
                TOUCHING.set(ids);
            },
        );
        listen(
            window,
            &["pointerdown", "pointerup", "pointercancel"],
            |event: web_sys::PointerEvent| POINTER_DOWN.set(event.type_() == "pointerdown"),
        );
    }

    /// capture 段で受けて、eframe のリスナーより先に値を入れておく
    fn listen<E: FromWasmAbi + 'static>(
        window: &web_sys::Window,
        names: &[&str],
        on_event: impl FnMut(E) + 'static,
    ) {
        let listener = Closure::<dyn FnMut(E)>::new(on_event);
        for name in names {
            let _ = window.add_event_listener_with_callback_and_bool(
                name,
                listener.as_ref().unchecked_ref(),
                true,
            );
        }
        listener.forget();
    }
}

/// ペンは筆圧付きのマウスイベントで届く
#[cfg(target_os = "macos")]
pub mod mac_pen {
    use block2::RcBlock;
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventSubtype, NSEventType};
    use std::cell::Cell;
    use std::ptr::NonNull;

    thread_local! {
        static PRESSURE: Cell<Option<f32>> = const { Cell::new(None) };
    }

    pub fn pressure() -> Option<f32> {
        PRESSURE.with(Cell::get)
    }

    /// イベントループと同じメインスレッドで呼ぶ
    pub fn install() {
        let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            let pressure = read(unsafe { event.as_ref() });
            PRESSURE.with(|p| p.set(pressure));
            event.as_ptr()
        });
        // 離すときのイベントは筆圧 0 なので受けない(最後の点は直前の筆圧で終える)
        let mask =
            NSEventMask::LeftMouseDown | NSEventMask::LeftMouseDragged | NSEventMask::TabletPoint;
        let monitor =
            unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
        if monitor.is_none() {
            log::warn!("ペンの筆圧を受け取れません(イベントモニターの登録に失敗)");
        }
        std::mem::forget(monitor);
    }

    fn read(event: &NSEvent) -> Option<f32> {
        // subtype はマウスイベントでだけ読める(TabletPoint で読むと例外になりうる)
        let from_pen = event.r#type() == NSEventType::TabletPoint
            || event.subtype() == NSEventSubtype::TabletPoint;
        // トラックパッドの押し込みも pressure を持つので、ペンのときだけ読む
        from_pen.then(|| event.pressure().clamp(0.0, 1.0))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2_core_foundation::CGPoint;
        use objc2_core_graphics::{CGEvent, CGEventField, CGEventType, CGMouseButton};

        fn drag(subtype: NSEventSubtype, pressure: f64) -> Option<f32> {
            let cg = CGEvent::new_mouse_event(
                None,
                CGEventType::LeftMouseDragged,
                CGPoint { x: 10.0, y: 10.0 },
                CGMouseButton::Left,
            );
            let cg = cg.as_deref();
            CGEvent::set_integer_value_field(cg, CGEventField::MouseEventSubtype, subtype.0 as i64);
            for field in [
                CGEventField::MouseEventPressure,
                CGEventField::TabletEventPointPressure,
            ] {
                CGEvent::set_double_value_field(cg, field, pressure);
            }
            read(&NSEvent::eventWithCGEvent(cg.unwrap()).unwrap())
        }

        #[test]
        fn only_pen_events_carry_pressure() {
            for want in [0.25, 0.75] {
                let got = drag(NSEventSubtype::TabletPoint, want).expect("ペンの筆圧");
                assert!((got as f64 - want).abs() < 0.01, "{got} != {want}");
            }
            assert_eq!(drag(NSEventSubtype(0), 0.5), None);
        }
    }
}
