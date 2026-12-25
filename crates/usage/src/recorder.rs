//! 毎フレームの様子から出来事を拾い、続きものを1件にまとめる。

use crate::name::action_name;
use crate::{By, Entry, Event, Refusal, Undone, VERSION, op_name};
use keymap::Action;

/// 同じ部品の値の変化がこれだけ途切れたら、別の操作とみなす(スライダーのドラッグは毎フレーム変わる)
const CHANGE_GAP_MS: u64 = 700;

/// 始まって、まだ終わっていないもの
#[derive(Clone, Debug, PartialEq)]
struct Open {
    name: String,
    since: u64,
}

#[derive(Default)]
pub struct Recorder {
    now: u64,
    started: bool,
    entries: Vec<Entry>,
    /// 道具と、ペンか
    stroke: Option<(Open, bool)>,
    held: Vec<(Action, By, u64)>,
    /// 値を動かしている部品と、最後に変わった時刻
    changing: Option<(Open, u64)>,
    modal: Option<Open>,
    /// このフレームで押した部品。モーダルを閉じた部品として使う
    clicked: Option<String>,
    layer: Option<String>,
    panels: Option<bool>,
    canvas: Option<[u32; 2]>,
    away_since: Option<u64>,
}

impl Recorder {
    /// フレームの頭に呼ぶ。`now` は起動からのミリ秒
    pub fn tick(&mut self, now: u64) {
        self.now = now;
        self.clicked = None;
        if self
            .changing
            .as_ref()
            .is_some_and(|(_, last)| now.saturating_sub(*last) > CHANGE_GAP_MS)
        {
            self.finish_change();
        }
    }

    /// 最初の1回だけ残す
    pub fn start(&mut self, build: &str, os: &str, window: [u32; 2]) {
        if !std::mem::replace(&mut self.started, true) {
            let (build, os) = (build.to_owned(), os.to_owned());
            self.push(Event::Start {
                v: VERSION,
                build,
                os,
                window,
            });
        }
    }

    pub fn canvas(&mut self, size: [u32; 2]) {
        if self.canvas.replace(size) != Some(size) {
            self.push(Event::Canvas { size });
        }
    }

    /// キーを押した瞬間
    pub fn key(&mut self, action: Action) {
        self.finish_change();
        self.push(Event::Use {
            op: action_name(action),
            by: By::Key,
            ms: None,
        });
    }

    /// 押し続けている操作の全部。離したものから、押していた時間と一緒に残す
    pub fn holding(&mut self, held: &[(Action, By)]) {
        let now = self.now;
        let (still, released): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(action, by, _)| held.contains(&(*action, *by)));
        self.held = still;
        for (action, by, since) in released {
            self.push_at(
                since,
                Event::Use {
                    op: action_name(action),
                    by,
                    ms: Some(now - since),
                },
            );
        }
        for &(action, by) in held {
            if !self.held.iter().any(|h| (h.0, h.1) == (action, by)) {
                self.held.push((action, by, now));
            }
        }
    }

    /// 部品を押した。押し続ける部品は [`Self::holding`] で残すので、ここでは数えない
    pub fn clicked(&mut self, label: &str) {
        self.finish_change();
        let op = op_name(label);
        let held = [
            Action::TakeColor,
            Action::TakeWater,
            Action::WipeBrush,
            Action::FastForward,
        ];
        if !held.iter().any(|a| action_name(*a) == op) {
            self.push(Event::Use {
                op: op.clone(),
                by: By::Pointer,
                ms: None,
            });
        }
        self.clicked = Some(op);
    }

    /// 部品の値が変わった(スライダー・文字の入力)。続く変化は1件にまとめる
    pub fn changed(&mut self, label: &str) {
        let op = op_name(label);
        match &mut self.changing {
            Some((open, last)) if open.name == op => *last = self.now,
            _ => {
                self.finish_change();
                let open = Open {
                    name: op,
                    since: self.now,
                };
                self.changing = Some((open, self.now));
            }
        }
    }

    /// 描いている間の道具と、ペンか。描いていなければ None
    pub fn stroke(&mut self, drawing: Option<(&str, bool)>) {
        match (&self.stroke, drawing) {
            (None, Some((tool, pen))) => {
                self.finish_change();
                self.stroke = Some((self.open(tool), pen));
            }
            (Some(_), None) => self.finish_stroke(),
            _ => {}
        }
    }

    /// 開いているモーダル。[`Self::clicked`] の後に呼ぶ
    pub fn modal(&mut self, id: Option<&str>) {
        if self.modal.as_ref().map(|m| m.name.as_str()) == id {
            return;
        }
        self.finish_modal();
        self.modal = id.map(|id| self.open(id));
    }

    /// 起動したときの値は残さず、変わったときだけ残す
    pub fn layer(&mut self, layer: &str) {
        if self
            .layer
            .replace(layer.to_owned())
            .is_some_and(|before| before != layer)
        {
            self.push(Event::Layer {
                layer: layer.to_owned(),
            });
        }
    }

    pub fn panels(&mut self, shown: bool) {
        if self.panels.replace(shown).is_some_and(|b| b != shown) {
            self.push(Event::Panels { shown });
        }
    }

    pub fn focused(&mut self, focused: bool) {
        match (self.away_since, focused) {
            (None, false) => self.away_since = Some(self.now),
            (Some(_), true) => self.finish_away(),
            _ => {}
        }
    }

    pub fn undone(&mut self, kind: Undone) {
        self.push(Event::Undo { kind });
    }

    pub fn refused(&mut self, why: Refusal) {
        self.push(Event::Refused { why });
    }

    /// 画像を待ってから残すので、押した時刻を渡す
    pub fn mark(&mut self, at: u64, shot: Option<&str>) {
        let shot = shot.map(str::to_owned);
        self.push_at(at, Event::Mark { shot });
    }

    /// 途中のものを締めて終わる
    pub fn end(&mut self) {
        self.holding(&[]);
        self.finish_change();
        self.finish_stroke();
        self.finish_modal();
        self.finish_away();
        self.push(Event::End);
    }

    /// 溜まった分を取り出す
    pub fn take(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.entries)
    }

    fn open(&self, name: &str) -> Open {
        Open {
            name: name.to_owned(),
            since: self.now,
        }
    }

    fn finish_change(&mut self) {
        if let Some((open, last)) = self.changing.take() {
            self.push_at(
                open.since,
                Event::Use {
                    op: open.name,
                    by: By::Pointer,
                    ms: Some(last - open.since),
                },
            );
        }
    }

    fn finish_stroke(&mut self) {
        if let Some((open, pen)) = self.stroke.take() {
            self.push_at(
                open.since,
                Event::Stroke {
                    tool: open.name,
                    pen,
                    ms: self.now - open.since,
                },
            );
        }
    }

    fn finish_modal(&mut self) {
        if let Some(open) = self.modal.take() {
            self.push_at(
                open.since,
                Event::Modal {
                    id: open.name,
                    ms: self.now - open.since,
                    by: self.clicked.clone(),
                },
            );
        }
    }

    fn finish_away(&mut self) {
        if let Some(since) = self.away_since.take() {
            self.push_at(
                since,
                Event::Away {
                    ms: self.now - since,
                },
            );
        }
    }

    fn push(&mut self, event: Event) {
        self.push_at(self.now, event);
    }

    fn push_at(&mut self, t: u64, event: Event) {
        self.entries.push(Entry { t, event });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(op: &str, by: By, ms: Option<u64>) -> Event {
        Event::Use {
            op: op.to_owned(),
            by,
            ms,
        }
    }

    fn entry(t: u64, event: Event) -> Entry {
        Entry { t, event }
    }

    #[test]
    fn dragging_a_slider_is_one_use() {
        let mut r = Recorder::default();
        for t in [0, 16, 32, 48] {
            r.tick(t);
            r.changed("穂先の大きさ");
        }
        assert!(r.take().is_empty(), "動かしている途中");
        r.tick(1000);
        assert_eq!(
            r.take(),
            [entry(0, used("穂先の大きさ", By::Pointer, Some(48)))]
        );
    }

    #[test]
    fn held_button_is_one_use_with_its_length() {
        let mut r = Recorder::default();
        let water = (Action::TakeWater, By::Pointer);
        r.tick(100);
        r.holding(&[water]);
        r.tick(400);
        r.holding(&[water]);
        r.tick(500);
        r.holding(&[]);
        // 離した瞬間に届く「押した」は二重に数えない
        r.clicked("水");
        assert_eq!(
            r.take(),
            [entry(100, used("TakeWater", By::Pointer, Some(400)))]
        );
    }

    #[test]
    fn modal_keeps_how_it_was_closed() {
        let mut r = Recorder::default();
        let modal = |by: Option<&str>, ms| Event::Modal {
            id: "Clear".to_owned(),
            ms,
            by: by.map(str::to_owned),
        };
        r.tick(10);
        r.modal(Some("Clear"));
        r.tick(20);
        r.clicked("キャンセル");
        r.modal(None);
        assert_eq!(
            r.take(),
            [
                entry(20, used("キャンセル", By::Pointer, None)),
                entry(10, modal(Some("キャンセル"), 10))
            ]
        );
        r.tick(30);
        r.modal(Some("Clear"));
        r.tick(50);
        r.modal(None);
        assert_eq!(r.take(), [entry(30, modal(None, 20))]);
    }

    #[test]
    fn only_changes_of_state_are_kept() {
        let mut r = Recorder::default();
        r.tick(0);
        r.layer("Wet");
        r.panels(true);
        r.focused(true);
        r.tick(10);
        r.layer("Pen");
        r.layer("Pen");
        r.focused(false);
        r.tick(60);
        r.focused(true);
        assert_eq!(
            r.take(),
            [
                entry(
                    10,
                    Event::Layer {
                        layer: "Pen".to_owned()
                    }
                ),
                entry(10, Event::Away { ms: 50 })
            ]
        );
    }

    #[test]
    fn end_closes_what_is_open() {
        let mut r = Recorder::default();
        r.tick(0);
        r.stroke(Some(("Paint", true)));
        r.tick(80);
        r.end();
        assert_eq!(
            r.take(),
            [
                entry(
                    0,
                    Event::Stroke {
                        tool: "Paint".to_owned(),
                        pen: true,
                        ms: 80
                    }
                ),
                entry(80, Event::End)
            ]
        );
    }
}
