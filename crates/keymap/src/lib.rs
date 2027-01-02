#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    ToggleHelp,
    Mark,
    Cancel,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    HoldEyedropper,
    HoldErase,
    FastForward,
    FastForwardToLevel,
    ShowWater,
    Dry,
    TogglePanels,
    ResetView,
    Zoom,
    RotateView,
    Pan,
    ResizeBrush,
    /// 押し方の並びがスロットの並び(0〜3)
    TakeColor,
    TakeWater,
    WipeBrush,
    WashBrush,
    AddColor,
    SwitchColor,
    ConfirmSelect,
    SnapRotate,
}

impl Action {
    pub const ALL: [Action; 28] = [
        Action::ToggleHelp,
        Action::Mark,
        Action::Cancel,
        Action::Open,
        Action::Save,
        Action::SaveAs,
        Action::Undo,
        Action::Redo,
        Action::HoldEyedropper,
        Action::HoldErase,
        Action::FastForward,
        Action::FastForwardToLevel,
        Action::ShowWater,
        Action::Dry,
        Action::TogglePanels,
        Action::ResetView,
        Action::Zoom,
        Action::RotateView,
        Action::Pan,
        Action::ResizeBrush,
        Action::TakeColor,
        Action::TakeWater,
        Action::WipeBrush,
        Action::WashBrush,
        Action::AddColor,
        Action::SwitchColor,
        Action::ConfirmSelect,
        Action::SnapRotate,
    ];
}

/// `ctrl` は macOS では Cmd に当たる(app が egui の `command` から作る)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
    };
    pub const SHIFT: Mods = Mods {
        shift: true,
        ..Mods::NONE
    };
    pub const CTRL: Mods = Mods {
        ctrl: true,
        ..Mods::NONE
    };
    pub const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        alt: false,
    };
    pub const CTRL_ALT: Mods = Mods {
        ctrl: true,
        shift: false,
        alt: true,
    };

    fn contains(self, other: Mods) -> bool {
        (self.ctrl || !other.ctrl) && (self.shift || !other.shift) && (self.alt || !other.alt)
    }
}

/// キー名は egui の `Key::from_name` が受け付ける名前で、操作説明にもそのまま出す
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Press(&'static str),
    Hold(&'static str),
    Mouse(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub mods: Mods,
    pub input: Input,
    pub then: &'static str,
}

impl Chord {
    /// Press は Ctrl+Z と Ctrl+Shift+Z を分けるため完全一致。Hold と Mouse は、Shift で色を持ち替えながら
    /// E で消すような組み合わせを妨げないよう、他の修飾キーが加わってもよい
    pub fn accepts(&self, pressed: Mods) -> bool {
        match self.input {
            Input::Press(_) => pressed == self.mods,
            Input::Hold(_) | Input::Mouse(_) => pressed.contains(self.mods),
        }
    }

    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.mods.ctrl {
            parts.push("Ctrl");
        }
        if self.mods.shift {
            parts.push("Shift");
        }
        if self.mods.alt {
            parts.push("Alt");
        }
        parts.push(match self.input {
            Input::Press(k) | Input::Hold(k) | Input::Mouse(k) => k,
        });
        if !self.then.is_empty() {
            parts.push(self.then);
        }
        parts.join("+")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub action: Action,
    pub chords: &'static [Chord],
    pub description: &'static str,
}

impl Binding {
    pub fn key_chord(&self) -> Option<&'static Chord> {
        self.chords
            .iter()
            .find(|c| matches!(c.input, Input::Press(_) | Input::Hold(_)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub note: &'static str,
    pub bindings: &'static [Binding],
}

const fn press(mods: Mods, key: &'static str) -> Chord {
    Chord {
        mods,
        input: Input::Press(key),
        then: "",
    }
}

const fn hold(key: &'static str) -> Chord {
    Chord {
        mods: Mods::NONE,
        input: Input::Hold(key),
        then: "",
    }
}

const fn mouse(mods: Mods, gesture: &'static str) -> Chord {
    Chord {
        mods,
        input: Input::Mouse(gesture),
        then: "",
    }
}

const fn b(action: Action, chords: &'static [Chord], description: &'static str) -> Binding {
    Binding {
        action,
        chords,
        description,
    }
}

pub const SECTIONS: &[Section] = &[
    Section {
        title: "全体",
        note: "",
        bindings: &[
            b(
                Action::ToggleHelp,
                &[press(Mods::NONE, "F1")],
                "この操作説明を開く / 閉じる",
            ),
            b(Action::Open, &[press(Mods::CTRL, "O")], "作品を開く"),
            b(
                Action::Save,
                &[press(Mods::CTRL, "S")],
                "開いている作品へ上書き保存(名前がなければ付けて保存)",
            ),
            b(
                Action::SaveAs,
                &[press(Mods::CTRL_SHIFT, "S")],
                "作品に名前を付けて保存",
            ),
            b(
                Action::Cancel,
                &[press(Mods::NONE, "Esc")],
                "範囲選択の変形・水張りの囲み・スポイトの待機をやめる",
            ),
            b(
                Action::Mark,
                &[press(Mods::NONE, "F2")],
                "使いにくかった所に印を付ける(手元のログに画面ごと残る)",
            ),
            b(Action::Undo, &[press(Mods::CTRL, "Z")], "元に戻す"),
            b(
                Action::Redo,
                &[press(Mods::CTRL_SHIFT, "Z"), press(Mods::CTRL, "Y")],
                "やり直し",
            ),
            b(Action::Dry, &[press(Mods::SHIFT, "D")], "乾かす(固定)"),
            b(
                Action::FastForwardToLevel,
                &[press(Mods::SHIFT, "F")],
                "決めた水位まで早送り / 止める",
            ),
            b(
                Action::TogglePanels,
                &[press(Mods::NONE, "P")],
                "左右のパネルを隠す / 出す",
            ),
        ],
    },
    Section {
        title: "押している間だけ",
        note: "離すと元のツールへ戻る",
        bindings: &[
            b(
                Action::HoldEyedropper,
                &[hold("I")],
                "筆へのスポイト(水彩レイヤーのとき)。長く押すほど濃く取る",
            ),
            b(Action::HoldErase, &[hold("E")], "いまのレイヤーの消しゴム"),
            b(
                Action::FastForward,
                &[hold("F")],
                "早送り(乾燥・にじみ・筆の補充がそろって速まる)",
            ),
        ],
    },
    Section {
        title: "表示",
        note: "",
        bindings: &[
            b(
                Action::Zoom,
                &[mouse(Mods::NONE, "ホイール")],
                "カーソルを中心に拡大・縮小",
            ),
            b(
                Action::RotateView,
                &[mouse(Mods::SHIFT, "ホイール")],
                "15° ずつ回転",
            ),
            b(
                Action::Pan,
                &[
                    mouse(Mods::NONE, "中ボタン+ドラッグ"),
                    Chord {
                        then: "ドラッグ",
                        ..hold("Space")
                    },
                ],
                "表示を動かす(拡大か回転しているとき)",
            ),
            b(
                Action::ShowWater,
                &[press(Mods::NONE, "L")],
                "水位を見る / 消す",
            ),
            b(
                Action::ResetView,
                &[press(Mods::NONE, "V")],
                "全体表示に戻す",
            ),
        ],
    },
    Section {
        title: "筆と色",
        note: "",
        bindings: &[
            b(
                Action::ResizeBrush,
                &[mouse(Mods::CTRL_ALT, "ドラッグ")],
                "いまのツールの太さを変える(横に動かす)",
            ),
            b(
                Action::TakeColor,
                &[hold("1"), hold("2"), hold("3"), hold("4")],
                "塗る色 1〜4 を筆に取る(水彩レイヤーのとき)",
            ),
            b(
                Action::TakeWater,
                &[hold("W")],
                "筆に水を含ませる(水彩レイヤーのとき)",
            ),
            b(
                Action::WipeBrush,
                &[hold("R")],
                "筆を拭う(水彩レイヤーのとき)",
            ),
            b(
                Action::WashBrush,
                &[press(Mods::NONE, "Q")],
                "筆を洗う(水彩レイヤーのとき)",
            ),
            b(
                Action::AddColor,
                &[
                    mouse(Mods::NONE, "色スウォッチを押す"),
                    mouse(Mods::NONE, "スポイトでクリック"),
                ],
                "今の筆の色に足して混ぜる",
            ),
            b(
                Action::SwitchColor,
                &[
                    mouse(Mods::SHIFT, "色スウォッチを押す"),
                    mouse(Mods::SHIFT, "スポイトでクリック"),
                ],
                "その色に持ち替える",
            ),
        ],
    },
    Section {
        title: "範囲選択(線画)",
        note: "",
        bindings: &[
            b(Action::ConfirmSelect, &[press(Mods::NONE, "Enter")], "確定"),
            b(
                Action::SnapRotate,
                &[mouse(Mods::SHIFT, "回転ハンドルのドラッグ")],
                "15° 刻みで回す",
            ),
        ],
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickKey {
    Shift,
    Act(Action),
}

impl QuickKey {
    pub fn works_while_held(self) -> bool {
        match self {
            Self::Shift => true,
            Self::Act(action) => binding(action)
                .key_chord()
                .is_some_and(|chord| matches!(chord.input, Input::Hold(_))),
        }
    }
}

/// キーボードの無い端末で、画面の左端に並べるキー
pub const QUICK_KEY_GROUPS: &[&[(&str, QuickKey)]] = &[
    &[
        ("Shift", QuickKey::Shift),
        ("消しゴム", QuickKey::Act(Action::HoldErase)),
    ],
    &[
        ("元に戻す", QuickKey::Act(Action::Undo)),
        ("やり直し", QuickKey::Act(Action::Redo)),
    ],
    &[("パネル", QuickKey::Act(Action::TogglePanels))],
];

pub fn binding(action: Action) -> &'static Binding {
    SECTIONS
        .iter()
        .flat_map(|s| s.bindings)
        .find(|b| b.action == action)
        .expect("すべての Action は SECTIONS に載っている(テスト every_action_is_listed_once)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn all_bindings() -> impl Iterator<Item = &'static Binding> {
        SECTIONS.iter().flat_map(|s| s.bindings)
    }

    #[test]
    fn every_action_is_listed_once() {
        for action in Action::ALL {
            let n = all_bindings().filter(|b| b.action == action).count();
            assert_eq!(n, 1, "{action:?} が表に {n} 回");
        }
    }

    #[test]
    fn every_section_and_binding_is_filled() {
        for section in SECTIONS {
            assert!(!section.title.is_empty());
            assert!(!section.bindings.is_empty(), "{} が空", section.title);
        }
        for binding in all_bindings() {
            assert!(!binding.description.is_empty(), "{:?}", binding.action);
            assert!(!binding.chords.is_empty(), "{:?}", binding.action);
        }
    }

    #[test]
    fn no_key_chord_is_bound_twice() {
        let mut seen = HashSet::new();
        for binding in all_bindings() {
            for chord in binding.chords {
                let key = match chord.input {
                    Input::Press(k) | Input::Hold(k) => k,
                    Input::Mouse(_) => continue,
                };
                assert!(
                    seen.insert((key, chord.mods.ctrl, chord.mods.shift, chord.mods.alt)),
                    "{} が2回割り当てられている",
                    chord.label()
                );
            }
        }
    }

    #[test]
    fn every_quick_key_has_a_key_to_press() {
        for (label, key) in QUICK_KEY_GROUPS.iter().copied().flatten() {
            if let QuickKey::Act(action) = key {
                assert!(binding(*action).key_chord().is_some(), "{label}");
            }
        }
    }

    #[test]
    fn labels_join_modifiers_and_input() {
        assert_eq!(binding(Action::Redo).chords[0].label(), "Ctrl+Shift+Z");
        assert_eq!(binding(Action::Pan).chords[1].label(), "Space+ドラッグ");
        assert_eq!(
            binding(Action::ResizeBrush).chords[0].label(),
            "Ctrl+Alt+ドラッグ"
        );
    }

    #[test]
    fn press_needs_exact_modifiers() {
        let undo = binding(Action::Undo).chords[0];
        assert!(undo.accepts(Mods::CTRL));
        assert!(
            !undo.accepts(Mods::CTRL_SHIFT),
            "Ctrl+Shift+Z で元に戻すが走る"
        );
        assert!(!undo.accepts(Mods::NONE));
    }

    #[test]
    fn hold_and_mouse_allow_extra_modifiers() {
        let erase = binding(Action::HoldErase).chords[0];
        assert!(erase.accepts(Mods::NONE));
        assert!(erase.accepts(Mods::SHIFT));
        let resize = binding(Action::ResizeBrush).chords[0];
        assert!(resize.accepts(Mods::CTRL_ALT));
        assert!(!resize.accepts(Mods::CTRL), "Alt なしで太さが変わる");
    }
}
