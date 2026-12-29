use keymap::Action;

/// 回数を比べられるよう、ログではキーと同じ名前([`Action`])にそろえる
pub const BUTTONS: &[(&str, Action)] = &[
    ("元に戻す", Action::Undo),
    ("やり直し", Action::Redo),
    ("乾かす(固定)", Action::Dry),
    ("⏩ 早送り", Action::FastForward),
    ("⏩ この水位まで", Action::FastForwardToLevel),
    ("水位を見る", Action::ShowWater),
    ("水", Action::TakeWater),
    ("拭う", Action::WipeBrush),
    ("洗う", Action::WashBrush),
    ("💧 スポイト", Action::HoldEyedropper),
    ("消しゴム", Action::HoldErase),
    ("消す", Action::HoldErase),
    ("確定", Action::ConfirmSelect),
    ("全体表示に戻す", Action::ResetView),
    ("左右のパネルを隠す", Action::TogglePanels),
    ("左右のパネルを出す", Action::TogglePanels),
    ("開く…", Action::Open),
    ("上書き保存", Action::Save),
    ("名前を付けて保存…", Action::SaveAs),
    ("操作説明…", Action::ToggleHelp),
];

/// 部品の名前は「読込: パレット名」「「色名」を削除する」の形でユーザーが付けた名前を含むので、
/// 「: 」より後と「」の中を捨てる
pub fn op_name(label: &str) -> String {
    let label = label.split(": ").next().unwrap_or_default();
    if let Some((_, action)) = BUTTONS
        .iter()
        .find(|(name, action)| is_button(label, name, *action))
    {
        return action_name(*action);
    }
    // 名前そのものに「」が入っていても漏れないよう、最初の「から最後の」までを捨てる
    let label = match (label.find('「'), label.rfind('」')) {
        (Some(open), Some(close)) if open < close => {
            format!("{}「{}", &label[..open], &label[close..])
        }
        _ => label.to_owned(),
    };
    let mut out = String::new();
    let mut in_number = false;
    for c in label.chars() {
        let digit = c.is_ascii_digit();
        if !digit {
            out.push(c);
        } else if !in_number {
            out.push('n');
        }
        in_number = digit;
    }
    if out.starts_with("塗る色 n") {
        return action_name(Action::TakeColor);
    }
    out
}

/// メニューの項目は、右端に出すキーも名前に入る(「上書き保存 Ctrl+S」)
fn is_button(label: &str, name: &str, action: Action) -> bool {
    label.strip_prefix(name).is_some_and(|rest| {
        let key = rest.trim_start();
        key.is_empty()
            || keymap::binding(action)
                .chords
                .iter()
                .any(|c| c.label() == key)
    })
}

pub(crate) fn action_name(action: Action) -> String {
    format!("{action:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_names_are_dropped() {
        assert_eq!(op_name("開く: 秘密の絵"), "開く");
        assert_eq!(op_name("読込: a: b"), "読込");
        assert_eq!(op_name("「わたしの青」を削除する"), "「」を削除する");
        assert_eq!(
            op_name("「わたしの「青」その2」を削除する"),
            "「」を削除する"
        );
        assert_eq!(op_name("塗る色 2: 「青」"), "TakeColor");
    }

    #[test]
    fn numbers_are_folded() {
        assert_eq!(op_name("乾いた層 12"), "乾いた層 n");
        assert_eq!(op_name("色をつくる(#3)…"), "色をつくる(#n)…");
    }

    #[test]
    fn buttons_share_names_with_keys() {
        assert_eq!(op_name("乾かす(固定)"), "Dry");
        assert_eq!(op_name("上書き保存 Ctrl+S"), "Save");
        assert_eq!(op_name("操作説明… F1"), "ToggleHelp");
        assert_eq!(op_name("消しゴムの太さ"), "消しゴムの太さ");
        assert_eq!(op_name("塗る色 1: ハンザイエロー"), "TakeColor");
    }
}
