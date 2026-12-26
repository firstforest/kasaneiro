//! 使い方のログの画面側: egui の出来事と状態の変化を [`usage::Recorder`] へ渡し、ファイルへ書く。
//! 部品ごとの記録は書かない。押した部品は、egui が読み上げ用に積む `OutputEvent` から名前で拾う。

use crate::input::PointerSource;
use crate::ui::{SWATCH_WATER, SWATCH_WIPE};
use crate::{PaintApp, keys, keys_free};
use ::usage::{By, Recorder, Refusal, Undone};
use eframe::egui;
use keymap::Action;
use std::path::PathBuf;
use std::sync::Arc;
use store::usage::UsageFile;

const WRITE_INTERVAL_MS: u64 = 5000;
/// 印の画像が届かなくても、これだけ待ったら印だけ残す
const SHOT_TIMEOUT_MS: u64 = 1000;

pub(crate) struct UsageLog {
    recorder: Recorder,
    file: UsageFile,
    build: String,
    now: u64,
    written: u64,
    /// 画像の到着を待っている印の時刻
    marking: Option<u64>,
}

/// スクショの要求に付ける札。ほかの要求への返答と区別する
struct MarkShot;

fn now_ms(ctx: &egui::Context) -> u64 {
    (ctx.input(|i| i.time) * 1000.0) as u64
}

/// 届いたスクショ。`mark` = 印のために撮ったものか
pub(crate) fn arrived_screenshot(ctx: &egui::Context, mark: bool) -> Option<Arc<egui::ColorImage>> {
    ctx.input(|i| {
        i.raw.events.iter().rev().find_map(|e| {
            let egui::Event::Screenshot {
                image, user_data, ..
            } = e
            else {
                return None;
            };
            let is_mark = user_data.data.as_ref().is_some_and(|d| d.is::<MarkShot>());
            (is_mark == mark).then(|| image.clone())
        })
    })
}

/// このフレームで使った部品の名前。1フレームで使う部品は1つなので、最後に積まれた名前を採る
/// (`name_button` で付け直した名前は、元の名前の後に積まれる)
fn used_widget(ctx: &egui::Context) -> Option<(bool, String)> {
    use egui::output::OutputEvent;
    ctx.output(|o| {
        o.events.iter().rev().find_map(|event| {
            let (clicked, info) = match event {
                OutputEvent::Clicked(info)
                | OutputEvent::DoubleClicked(info)
                | OutputEvent::TripleClicked(info) => (true, info),
                OutputEvent::ValueChanged(info) => (false, info),
                OutputEvent::FocusGained(_) | OutputEvent::TextSelectionChanged(_) => return None,
            };
            let name = info.label.as_ref().or(info.hint_text.as_ref())?;
            Some((clicked, name.clone()))
        })
    })
}

impl PaintApp {
    /// 使い方のログを `dir` に取り始める。呼ばなければ取らない(Web 版・e2e)
    pub fn with_usage_log(mut self, dir: PathBuf, build: String) -> Self {
        self.usage = Some(UsageLog {
            recorder: Recorder::default(),
            file: UsageFile::new(dir),
            build,
            now: 0,
            written: 0,
            marking: None,
        });
        self
    }

    /// フレームの頭で、操作の処理がモーダルや筆の状態を変える前に呼ぶ
    pub(crate) fn usage_keys(&mut self, ctx: &egui::Context) {
        let mark = ctx.input(|i| keys::pressed_once(i, Action::Mark));
        if mark && self.usage.is_none() {
            self.status_msg = Some("使い方のログを取っていません".to_owned());
        }
        let free = keys_free(self, ctx);
        let accepts_press = free && !self.studio.is_painting();
        let Some(log) = &mut self.usage else {
            return;
        };
        log.now = now_ms(ctx);
        log.recorder.tick(log.now);
        let mut held = Vec::new();
        for action in Action::ALL {
            // 印は usage_mark が残す
            if accepts_press
                && action != Action::Mark
                && ctx.input(|i| keys::pressed_once(i, action))
            {
                log.recorder.key(action);
            }
            if free && ctx.input(|i| keys::held(i, action)) {
                held.push((action, By::Key));
            }
        }
        match self.swatch_held {
            Some(SWATCH_WATER) => held.push((Action::TakeWater, By::Pointer)),
            Some(SWATCH_WIPE) => held.push((Action::WipeBrush, By::Pointer)),
            Some(_) => held.push((Action::TakeColor, By::Pointer)),
            None => {}
        }
        if self.fast_forward_button {
            held.push((Action::FastForward, By::Pointer));
        }
        log.recorder.holding(&held);
        if mark && log.marking.is_none() {
            log.marking = Some(log.now);
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                MarkShot,
            )));
        }
    }

    /// フレームの最後で、操作の結果が出そろってから呼ぶ
    pub(crate) fn usage_frame(&mut self, ctx: &egui::Context) {
        self.usage_mark(ctx);
        let modal = match self.file_modal {
            Some(modal) => Some(format!("{modal:?}")),
            None => self.palette_ui.color_modal.then(|| "Color".to_owned()),
        };
        let drawing = if self.studio.is_painting() {
            Some((
                format!("{:?}", self.studio.tools().tool()),
                self.pen.is_active(),
            ))
        } else {
            self.mixpad
                .painting
                .then(|| ("MixPad".to_owned(), self.mixpad.pen.is_active()))
        };
        let Some(log) = &mut self.usage else {
            return;
        };
        let r = &mut log.recorder;
        let size = ctx.content_rect().size();
        r.start(
            &log.build,
            std::env::consts::OS,
            [size.x as u32, size.y as u32],
        );
        r.canvas([
            self.studio.canvas_spec().width,
            self.studio.canvas_spec().height,
        ]);
        match used_widget(ctx) {
            Some((true, name)) => r.clicked(&name),
            Some((false, name)) => r.changed(&name),
            None => {}
        }
        r.modal(modal.as_deref());
        r.stroke(drawing.as_ref().map(|(tool, pen)| (tool.as_str(), *pen)));
        r.layer(&format!("{:?}", self.studio.tools().active()));
        r.panels(!self.panels_hidden);
        r.focused(ctx.input(|i| i.focused));
        if log.now.saturating_sub(log.written) >= WRITE_INTERVAL_MS {
            self.write_usage();
        }
    }

    fn usage_mark(&mut self, ctx: &egui::Context) {
        let Some(log) = &mut self.usage else {
            return;
        };
        let Some(at) = log.marking else {
            return;
        };
        let image = arrived_screenshot(ctx, true);
        if image.is_none() && log.now.saturating_sub(at) < SHOT_TIMEOUT_MS {
            return;
        }
        log.marking = None;
        let shot = image.map(|image| {
            let name = log.file.shot_name(at);
            let path = log.file.shot_path(&name);
            // PNG の圧縮で描く手を止めない
            std::thread::spawn(move || {
                if let Err(e) = save_shot(&path, &image) {
                    log::warn!("印の画像を書けません: {e}");
                }
            });
            name
        });
        log.recorder.mark(at, shot.as_deref());
        // 画像に写らないよう、撮ってから知らせる
        self.status_msg = Some("印を付けました".to_owned());
        self.write_usage();
    }

    /// 書けなければ一度だけ知らせて、取るのをやめる
    fn write_usage(&mut self) {
        let Some(log) = &mut self.usage else {
            return;
        };
        log.written = log.now;
        let entries = log.recorder.take();
        if !entries.is_empty()
            && let Err(e) = log.file.append(&entries)
        {
            log::warn!("使い方のログを取れません: {e}");
            self.status_msg = Some(format!("使い方のログを取れません: {e}"));
            self.usage = None;
        }
    }

    pub(crate) fn usage_end(&mut self) {
        if let Some(log) = &mut self.usage {
            log.recorder.end();
            self.write_usage();
        }
    }

    pub(crate) fn usage_refused(&mut self, why: Refusal) {
        if let Some(log) = &mut self.usage {
            log.recorder.refused(why);
        }
    }

    pub(crate) fn usage_undone(&mut self, kind: Undone) {
        if let Some(log) = &mut self.usage {
            log.recorder.undone(kind);
        }
    }
}

fn save_shot(path: &std::path::Path, image: &egui::ColorImage) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let [w, h] = image.size;
    image::save_buffer(
        path,
        image.as_raw(),
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| e.to_string())
}
