//! ログの集計。描く手が止まった所を中心に数え、Markdown で返す。
//! 直すかどうかは決めない(読む側が、印の画像やコードと合わせて判断する)。

#![expect(
    clippy::wildcard_enum_match_arm,
    reason = "表ごとに要る出来事だけを拾う。出来事を足したことには describe の網羅で気づく"
)]

use crate::name::action_name;
use crate::{By, Entry, Event};
use keymap::{Action, Input};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// 印の前をさかのぼる長さ
const BEFORE_MARK_MS: u64 = 60_000;
/// 筆と筆の間がこれ以上なら「止まった」
const LONG_GAP_MS: u64 = 10_000;
/// 筆と筆の間は、描いていた時間にこれまでしか入れない(席を外した時間を数えない)
const IDLE_MS: u64 = 5 * 60_000;
/// 操作の直後とみなす長さ
const SOON_MS: u64 = 3000;
/// 別の日にこれだけ起きていたら ★ を付ける
const REPEATED_DAYS: usize = 3;
const ROWS: usize = 20;
/// 混色皿のストロークの道具名(app が付ける)
const MIX_PAD: &str = "MixPad";

/// 起動1回分のログ
pub struct Session {
    /// `YYYYMMDD-HHMMSS`
    name: String,
    /// 始まった時刻の順
    entries: Vec<Entry>,
}

impl Session {
    pub fn new(name: String, mut entries: Vec<Entry>) -> Self {
        entries.sort_by_key(|e| e.t);
        Self { name, entries }
    }

    fn day(&self) -> &str {
        self.name.split('-').next().unwrap_or_default()
    }

    /// キャンバスのストロークの始めと終わり
    fn strokes(&self) -> Vec<(u64, u64)> {
        self.entries
            .iter()
            .filter_map(|e| match &e.event {
                Event::Stroke { tool, ms, .. } if tool != MIX_PAD => Some((e.t, e.t + ms)),
                _ => None,
            })
            .collect()
    }

    /// 窓が裏にいた時間のうち、`from`〜`to` に入る分
    fn away(&self, from: u64, to: u64) -> u64 {
        self.entries
            .iter()
            .map(|e| match e.event {
                Event::Away { ms } => (e.t + ms).min(to).saturating_sub(e.t.max(from)),
                _ => 0,
            })
            .sum()
    }

    fn between(&self, from: u64, to: u64) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(move |e| (from..to).contains(&e.t))
    }

    fn gaps(&self) -> Vec<Gap> {
        self.strokes()
            .windows(2)
            .map(|pair| {
                let (from, to) = (pair[0].1, pair[1].0);
                Gap {
                    from,
                    ms: to.saturating_sub(from) - self.away(from, to),
                    ops: self
                        .between(from, to)
                        .filter_map(|e| gap_op(&e.event))
                        .collect(),
                }
            })
            .collect()
    }

    /// 描いていた時間
    fn active_ms(&self) -> u64 {
        let strokes: u64 = self.strokes().iter().map(|(from, to)| to - from).sum();
        let gaps: u64 = self.gaps().iter().map(|g| g.ms.min(IDLE_MS)).sum();
        strokes + gaps
    }
}

/// 筆を離してから次に下ろすまで
struct Gap {
    from: u64,
    ms: u64,
    ops: Vec<String>,
}

fn gap_op(event: &Event) -> Option<String> {
    match event {
        Event::Use { op, .. } => Some(op.clone()),
        Event::Stroke { .. } => Some("混色皿で混ぜる".to_owned()),
        Event::Refused { why } => Some(format!("断: {why:?}")),
        _ => None,
    }
}

/// 起きた回数と日
#[derive(Default)]
struct Seen<'a> {
    count: usize,
    ms: u64,
    days: BTreeSet<&'a str>,
    /// 最初に起きた所
    at: String,
}

impl<'a> Seen<'a> {
    fn add(&mut self, session: &'a Session, t: u64, ms: u64) {
        if self.count == 0 {
            self.at = format!("{} {}", session.name, clock(t));
        }
        self.count += 1;
        self.ms += ms;
        self.days.insert(session.day());
    }

    fn star(&self) -> &'static str {
        if self.days.len() >= REPEATED_DAYS {
            "★"
        } else {
            ""
        }
    }
}

fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn secs(ms: u64) -> String {
    format!("{:.1}秒", ms as f64 / 1000.0)
}

fn describe(event: &Event) -> String {
    match event {
        Event::Start { build, .. } => format!("起動({build})"),
        Event::Canvas { size } => format!("キャンバス {}×{}", size[0], size[1]),
        Event::Stroke { tool, pen, ms } => {
            let by = if *pen { "ペン" } else { "マウス" };
            format!("描く {tool} {by} {}", secs(*ms))
        }
        Event::Use { op, by, ms } => {
            let by = match by {
                By::Key => "キー",
                By::Pointer => "ボタン",
            };
            let ms = ms.map(|ms| format!(" {}", secs(ms))).unwrap_or_default();
            format!("{op} [{by}]{ms}")
        }
        Event::Modal { id, ms, by } => {
            let by = by.as_deref().unwrap_or("Esc か背景");
            format!("モーダル {id} を {} 開き「{by}」で閉じる", secs(*ms))
        }
        Event::Undo { kind } => format!("元に戻した {kind:?}"),
        Event::Refused { why } => format!("断られた {why:?}"),
        Event::Layer { layer } => format!("レイヤー → {layer}"),
        Event::Panels { shown } => format!("パネル {}", if *shown { "出す" } else { "隠す" }),
        Event::Away { ms } => format!("窓が裏 {}", secs(*ms)),
        Event::Mark { .. } => "印".to_owned(),
        Event::End => "終了".to_owned(),
    }
}

/// 行の数が多い順(同じなら名前順)に、[`ROWS`] 行まで
fn table(out: &mut String, head: &str, mut rows: Vec<(u64, String)>, empty: &str) {
    if rows.is_empty() {
        let _ = writeln!(out, "{empty}");
        return;
    }
    let columns = head.matches('|').count() - 1;
    let _ = writeln!(out, "{head}\n|{}", "---|".repeat(columns));
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, row) in rows.iter().take(ROWS) {
        let _ = writeln!(out, "{row}");
    }
    if rows.len() > ROWS {
        let _ = writeln!(out, "\nほか {} 行", rows.len() - ROWS);
    }
}

pub fn report(sessions: &[Session]) -> String {
    let mut out = String::from("# 使い方のログの集計\n\n");
    let hours = sessions.iter().map(Session::active_ms).sum::<u64>() as f64 / 3_600_000.0;
    summary(&mut out, sessions, hours);
    marks(&mut out, sessions);
    long_gaps(&mut out, sessions);
    ops_between_strokes(&mut out, sessions, hours);
    taken_back(&mut out, sessions);
    refused(&mut out, sessions);
    modals(&mut out, sessions);
    unused(&mut out, sessions);
    out
}

fn summary(out: &mut String, sessions: &[Session], hours: f64) {
    let days: BTreeSet<_> = sessions.iter().map(Session::day).collect();
    let _ = writeln!(
        out,
        "- 起動 {} 回 / {} 日({}〜{})",
        sessions.len(),
        days.len(),
        days.first().unwrap_or(&""),
        days.last().unwrap_or(&""),
    );
    let strokes: usize = sessions.iter().map(|s| s.strokes().len()).sum();
    let _ = writeln!(out, "- 描いていた時間 {hours:.2} 時間 / {strokes} 筆");
    let mut builds: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
    for s in sessions {
        for e in &s.entries {
            if let Event::Start { build, .. } = &e.event {
                let seen = builds.entry(build).or_insert((0, s.day()));
                seen.0 += 1;
                seen.1 = seen.1.min(s.day());
            }
        }
    }
    let mut builds: Vec<_> = builds.into_iter().collect();
    builds.sort_by_key(|(_, (_, first))| *first);
    let builds: Vec<_> = builds
        .iter()
        .map(|(build, (n, first))| format!("{build}({first} から {n} 回)"))
        .collect();
    let _ = writeln!(out, "- ビルド: {}", builds.join(" / "));
    let _ = writeln!(out, "- ★ = 別の日に {REPEATED_DAYS} 日以上起きた");
}

fn marks(out: &mut String, sessions: &[Session]) {
    out.push_str("\n## 1. 印(F2)と、その前60秒\n");
    let mut any = false;
    for s in sessions {
        for e in &s.entries {
            let Event::Mark { shot } = &e.event else {
                continue;
            };
            any = true;
            let shot = shot
                .as_ref()
                .map_or("画像なし".to_owned(), |name| format!("shots/{name}"));
            let _ = writeln!(out, "\n### {} {} — {shot}\n", s.name, clock(e.t));
            for before in s.between(e.t.saturating_sub(BEFORE_MARK_MS), e.t) {
                let ago = secs(e.t - before.t);
                let _ = writeln!(out, "- {ago}前: {}", describe(&before.event));
            }
        }
    }
    if !any {
        out.push_str("\nなし\n");
    }
}

fn long_gaps(out: &mut String, sessions: &[Session]) {
    let _ = writeln!(
        out,
        "\n## 2. 長く止まった所(筆と筆の間が {} 以上で、間に操作がある)\n",
        secs(LONG_GAP_MS)
    );
    let mut seen: BTreeMap<String, Seen> = BTreeMap::new();
    for s in sessions {
        for gap in s.gaps() {
            if gap.ms >= LONG_GAP_MS && !gap.ops.is_empty() {
                let mut ops = gap.ops;
                ops.dedup();
                seen.entry(ops.join(" → "))
                    .or_default()
                    .add(s, gap.from, gap.ms);
            }
        }
    }
    let rows = seen
        .iter()
        .map(|(ops, v)| {
            let row = format!(
                "| {} | {ops} | {} | {} | {} | {} |",
                v.star(),
                secs(v.ms),
                v.count,
                v.days.len(),
                v.at
            );
            (v.ms, row)
        })
        .collect();
    table(
        out,
        "| | 操作の並び | 合計 | 回 | 日 | 最初の所 |",
        rows,
        "なし",
    );
}

/// キーを押す・押し続けることでできる操作(マウスの操作はログに出ない)
fn key_actions() -> impl Iterator<Item = Action> {
    Action::ALL.into_iter().filter(|a| {
        let chords = keymap::binding(*a).chords;
        chords.iter().any(|c| !matches!(c.input, Input::Mouse(_)))
    })
}

fn ops_between_strokes(out: &mut String, sessions: &[Session], hours: f64) {
    out.push_str("\n## 3. 使った操作\n\n");
    #[derive(Default)]
    struct Op<'a> {
        seen: Seen<'a>,
        keys: usize,
        /// 挟まっていた長い間の数と合計
        long: (usize, u64),
    }
    let mut ops: BTreeMap<&str, Op> = BTreeMap::new();
    for s in sessions {
        for e in &s.entries {
            if let Event::Use { op, by, .. } = &e.event {
                let v = ops.entry(op).or_default();
                v.seen.add(s, e.t, 0);
                v.keys += usize::from(*by == By::Key);
            }
        }
        for gap in s.gaps().iter().filter(|g| g.ms >= LONG_GAP_MS) {
            for op in gap.ops.iter().collect::<BTreeSet<_>>() {
                if let Some(v) = ops.get_mut(op.as_str()) {
                    v.long.0 += 1;
                    v.long.1 += gap.ms;
                }
            }
        }
    }
    let with_key: BTreeSet<String> = key_actions().map(action_name).collect();
    let rows = ops
        .iter()
        .map(|(op, v)| {
            let buttons = v.seen.count - v.keys;
            let key = match (with_key.contains(*op), buttons > v.keys) {
                (true, true) => "あるがボタンが多い",
                (true, false) => "ある",
                (false, _) => "",
            };
            let long = match v.long {
                (0, _) => String::new(),
                (n, ms) => format!("{n} 回 {}", secs(ms)),
            };
            let per_hour = if hours > 0.0 {
                format!("{:.1}", v.seen.count as f64 / hours)
            } else {
                "-".to_owned()
            };
            let row = format!(
                "| {op} | {buttons} | {} | {per_hour} | {} | {long} | {key} |",
                v.keys,
                v.seen.days.len()
            );
            (v.seen.count as u64, row)
        })
        .collect();
    table(
        out,
        "| 操作 | ボタン | キー | 1時間あたり | 日 | 長く止まった間に挟まった | キーの割り当て |",
        rows,
        "なし",
    );
}

/// 操作のすぐ後に、描かずに戻した・同じ部品をまた押した・レイヤーを選び直した
fn taken_back(out: &mut String, sessions: &[Session]) {
    let _ = writeln!(
        out,
        "\n## 4. すぐやり直した操作({} 以内。描いた直後の「元に戻す」は除く)\n",
        secs(SOON_MS)
    );
    let mut seen: BTreeMap<(String, &str), Seen> = BTreeMap::new();
    let undo_redo = [Action::Undo, Action::Redo].map(action_name);
    for s in sessions {
        // 元に戻す操作そのものと、押し続ける操作・スライダーは相手にしない
        let steps: Vec<&Entry> = s
            .entries
            .iter()
            .filter(|e| match &e.event {
                Event::Use { op, .. } => !undo_redo.contains(op),
                Event::Stroke { .. } | Event::Undo { .. } | Event::Layer { .. } => true,
                _ => false,
            })
            .collect();
        for pair in steps.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if b.t - a.t > SOON_MS {
                continue;
            }
            let Event::Use { op, ms: None, .. } = &a.event else {
                continue;
            };
            let how = match &b.event {
                Event::Undo { .. } => "元に戻した",
                Event::Use { op: again, .. } if again == op => "同じものをまた押した",
                _ => continue,
            };
            seen.entry((op.clone(), how)).or_default().add(s, a.t, 0);
        }
        let layers: Vec<&Entry> = s
            .entries
            .iter()
            .filter(|e| matches!(e.event, Event::Layer { .. } | Event::Stroke { .. }))
            .collect();
        for pair in layers.windows(2) {
            if let (Event::Layer { layer }, Event::Layer { .. }) = (&pair[0].event, &pair[1].event)
                && pair[1].t - pair[0].t <= SOON_MS
            {
                seen.entry((format!("レイヤー → {layer}"), "描かずに選び直した"))
                    .or_default()
                    .add(s, pair[0].t, 0);
            }
        }
    }
    let rows = seen
        .iter()
        .map(|((op, how), v)| {
            let row = format!(
                "| {} | {op} | {how} | {} | {} | {} |",
                v.star(),
                v.count,
                v.days.len(),
                v.at
            );
            (v.count as u64, row)
        })
        .collect();
    table(
        out,
        "| | 操作 | その後 | 回 | 日 | 最初の所 |",
        rows,
        "なし",
    );
}

fn refused(out: &mut String, sessions: &[Session]) {
    out.push_str("\n## 5. 断られた操作\n\n");
    let mut seen: BTreeMap<String, Seen> = BTreeMap::new();
    for s in sessions {
        for e in &s.entries {
            if let Event::Refused { why } = &e.event {
                seen.entry(format!("{why:?}")).or_default().add(s, e.t, 0);
            }
        }
    }
    let rows = seen
        .iter()
        .map(|(why, v)| {
            let row = format!(
                "| {} | {why} | {} | {} | {} |",
                v.star(),
                v.count,
                v.days.len(),
                v.at
            );
            (v.count as u64, row)
        })
        .collect();
    table(out, "| | 理由 | 回 | 日 | 最初の所 |", rows, "なし");
}

fn modals(out: &mut String, sessions: &[Session]) {
    out.push_str("\n## 6. モーダル\n\n");
    #[derive(Default)]
    struct Modal<'a> {
        ms: Vec<u64>,
        by: BTreeMap<&'a str, usize>,
    }
    let mut seen: BTreeMap<&str, Modal> = BTreeMap::new();
    for e in sessions.iter().flat_map(|s| &s.entries) {
        if let Event::Modal { id, ms, by } = &e.event {
            let v = seen.entry(id).or_default();
            v.ms.push(*ms);
            *v.by
                .entry(by.as_deref().unwrap_or("Esc か背景"))
                .or_default() += 1;
        }
    }
    let rows = seen
        .iter_mut()
        .map(|(id, v)| {
            v.ms.sort_unstable();
            let by: Vec<_> = v.by.iter().map(|(by, n)| format!("{by} {n}")).collect();
            let row = format!(
                "| {id} | {} | {} | {} |",
                v.ms.len(),
                secs(v.ms[v.ms.len() / 2]),
                by.join("、")
            );
            (v.ms.len() as u64, row)
        })
        .collect();
    table(
        out,
        "| モーダル | 回 | 閉じるまで(中央値) | 閉じ方 |",
        rows,
        "なし",
    );
}

fn unused(out: &mut String, sessions: &[Session]) {
    out.push_str("\n## 7. 一度も使わなかった操作(キーの割り当てがあるもの)\n\n");
    let used: BTreeSet<&str> = sessions
        .iter()
        .flat_map(|s| &s.entries)
        .filter_map(|e| match &e.event {
            Event::Use { op, .. } => Some(op.as_str()),
            _ => None,
        })
        .collect();
    let mut any = false;
    // 印は使った操作でなく「印」として残る
    for action in key_actions().filter(|a| *a != Action::Mark) {
        let name = action_name(action);
        if !used.contains(name.as_str()) {
            any = true;
            let _ = writeln!(out, "- {name}: {}", keymap::binding(action).description);
        }
    }
    if !any {
        out.push_str("なし\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Refusal, Undone};

    fn stroke(t: u64, ms: u64) -> Entry {
        let tool = "Wet(Paint)".to_owned();
        let event = Event::Stroke {
            tool,
            pen: true,
            ms,
        };
        Entry { t, event }
    }

    fn used(t: u64, op: &str) -> Entry {
        let event = Event::Use {
            op: op.to_owned(),
            by: By::Pointer,
            ms: None,
        };
        Entry { t, event }
    }

    fn at(t: u64, event: Event) -> Entry {
        Entry { t, event }
    }

    fn session(day: &str, entries: Vec<Entry>) -> Session {
        Session::new(format!("{day}-100000"), entries)
    }

    #[test]
    fn gap_excludes_time_away() {
        let s = session(
            "20270101",
            vec![
                stroke(0, 1000),
                used(2000, "Dry"),
                stroke(31_000, 1000),
                at(5000, Event::Away { ms: 18_000 }),
            ],
        );
        let gaps = s.gaps();
        assert_eq!(gaps.len(), 1);
        assert_eq!((gaps[0].from, gaps[0].ms), (1000, 12_000));
        assert_eq!(s.active_ms(), 14_000);
        let text = report(&[s]);
        assert!(
            text.contains("|  | Dry | 12.0秒 | 1 | 1 | 20270101-100000 0:01 |"),
            "{text}"
        );
    }

    #[test]
    fn long_gaps_are_also_counted_per_op() {
        let s = session(
            "20270101",
            vec![
                stroke(0, 1000),
                used(2000, "色"),
                used(3000, "色"),
                stroke(21_000, 1000),
                used(23_000, "色"),
                stroke(24_000, 1000),
            ],
        );
        let text = report(&[s]);
        assert!(text.contains("| 色 | 3 | 0 | "), "{text}");
        assert!(text.contains("| 1 | 1 回 20.0秒 |  |"), "{text}");
    }

    #[test]
    fn overlapping_strokes_do_not_underflow() {
        let s = session(
            "20270101",
            vec![
                stroke(0, 5000),
                at(1000, Event::Away { ms: 100_000 }),
                stroke(4000, 10),
            ],
        );
        assert_eq!(s.gaps()[0].ms, 0);
    }

    #[test]
    fn undo_after_drawing_is_not_a_mistake() {
        let undo = |t| at(t, Event::Undo { kind: Undone::Wet });
        let s = session(
            "20270101",
            vec![
                stroke(0, 100),
                used(500, "Undo"),
                undo(500),
                used(10_000, "Dry"),
                used(11_000, "Undo"),
                undo(11_000),
            ],
        );
        let text = report(&[s]);
        let rows: Vec<_> = text.lines().filter(|l| l.contains("元に戻した")).collect();
        assert_eq!(
            rows,
            ["|  | Dry | 元に戻した | 1 | 1 | 20270101-100000 0:10 |"]
        );
    }

    #[test]
    fn star_needs_different_days() {
        let why = Refusal::DriedLayer;
        let refused = || vec![at(0, Event::Refused { why }), at(9, Event::Refused { why })];
        let two = [
            session("20270101", refused()),
            session("20270102", refused()),
        ];
        assert!(!report(&two).contains("| ★ |"));
        let days = ["20270101", "20270102", "20270103"];
        let three = days.map(|d| session(d, refused()));
        assert!(report(&three).contains("| ★ | DriedLayer | 6 | 3 |"));
    }

    #[test]
    fn mark_shows_what_came_before() {
        let shot = Some("a.png".to_owned());
        let s = session(
            "20270101",
            vec![
                used(1000, "古い操作"),
                used(65_000, "Dry"),
                at(70_000, Event::Mark { shot }),
            ],
        );
        let text = report(&[s]);
        let marks = text.split("## 2.").next().unwrap();
        assert!(marks.contains("shots/a.png"));
        assert!(marks.contains("- 5.0秒前: Dry [ボタン]"));
        assert!(!marks.contains("古い操作"));
    }

    #[test]
    fn mouse_only_actions_are_not_called_unused() {
        let text = report(&[session("20270101", vec![])]);
        let unused = text.split("## 7.").nth(1).unwrap();
        assert!(unused.contains("- WashBrush:"));
        assert!(!unused.contains("- Zoom:") && !unused.contains("- Mark:"));
    }
}
