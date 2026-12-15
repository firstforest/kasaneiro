//! キー・マウスの割り当ての一覧(操作説明に出す表)。実際の入力の判定は app が egui で行うので、
//! 割り当てを足したり変えたりしたら、この表も同じコミットで直す。

/// 1つの操作。`keys` は同じ操作になる別の押し方を並べる(「Ctrl+Shift+Z」と「Ctrl+Y」など)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub keys: &'static [&'static str],
    pub action: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    /// 節の全体にかかる条件(「押している間だけ」など)。なければ空
    pub note: &'static str,
    pub bindings: &'static [Binding],
}

/// 操作説明を開くキー。app はこの表示と同じキーで開く
pub const HELP_KEY: &str = "F1";

const fn b(keys: &'static [&'static str], action: &'static str) -> Binding {
    Binding { keys, action }
}

pub const SECTIONS: &[Section] = &[
    Section {
        title: "全体",
        note: "",
        bindings: &[
            b(&[HELP_KEY], "この操作説明を開く / 閉じる"),
            b(&["Ctrl+Z"], "元に戻す"),
            b(&["Ctrl+Shift+Z", "Ctrl+Y"], "やり直し"),
        ],
    },
    Section {
        title: "押している間だけ",
        note: "離すと元のツールへ戻る",
        bindings: &[
            b(
                &["I"],
                "筆へのスポイト(水彩レイヤーのとき)。キャンバスを押すとその色を筆に取る",
            ),
            b(&["E"], "いまのレイヤーの消しゴム"),
            b(&["F"], "早送り(乾燥・にじみ・筆の補充がそろって速まる)"),
        ],
    },
    Section {
        title: "表示",
        note: "",
        bindings: &[
            b(&["ホイール"], "カーソルを中心に拡大・縮小"),
            b(&["Shift+ホイール"], "15° ずつ回転"),
            b(
                &["中ボタン+ドラッグ", "Space+ドラッグ"],
                "表示を動かす(拡大か回転しているとき)",
            ),
        ],
    },
    Section {
        title: "筆と色",
        note: "",
        bindings: &[
            b(
                &["Ctrl+Alt+ドラッグ"],
                "いまのツールの太さを変える(横に動かす)",
            ),
            b(&["色スウォッチを押す"], "今の筆の色に足して混ぜる"),
            b(&["Shift+色スウォッチを押す"], "その色に持ち替える"),
        ],
    },
    Section {
        title: "範囲選択(線画)",
        note: "",
        bindings: &[
            b(&["Enter"], "確定"),
            b(&["Esc"], "取り消し(動かす前へ戻す)"),
            b(&["Shift+回転ハンドルのドラッグ"], "15° 刻みで回す"),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_section_and_binding_is_filled() {
        for section in SECTIONS {
            assert!(!section.title.is_empty());
            assert!(!section.bindings.is_empty(), "{} が空", section.title);
            for binding in section.bindings {
                assert!(!binding.action.is_empty());
                assert!(!binding.keys.is_empty(), "{} にキーがない", binding.action);
                assert!(binding.keys.iter().all(|k| !k.trim().is_empty()));
            }
        }
    }

    #[test]
    fn no_key_is_listed_twice_in_a_section() {
        for section in SECTIONS {
            let mut seen = HashSet::new();
            for key in section.bindings.iter().flat_map(|b| b.keys) {
                assert!(seen.insert(*key), "{} に {key} が2回ある", section.title);
            }
        }
    }

    #[test]
    fn help_key_is_listed() {
        assert!(
            SECTIONS
                .iter()
                .flat_map(|s| s.bindings)
                .any(|b| b.keys.contains(&HELP_KEY))
        );
    }
}
