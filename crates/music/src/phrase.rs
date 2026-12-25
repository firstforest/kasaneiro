//! 楽譜の書き方。旋律・分散和音・低音は空白区切りの列(数 = 鳴らす、`-` = 伸ばす、`.` = 休む)、
//! 打楽器は1文字が16分音符1つの列(1〜9 = 強さ、`.` = 休む)。

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mark {
    Play(f32),
    Hold,
    Rest,
}

fn mark(token: &str) -> Option<Mark> {
    match token {
        "-" => Some(Mark::Hold),
        "." => Some(Mark::Rest),
        n => n
            .parse()
            .ok()
            .filter(|n: &f32| n.is_finite())
            .map(Mark::Play),
    }
}

/// `lines` の `line` 行目(足りなければ頭へ戻る)の `at` 番目から始まる音と、その長さ
pub(crate) fn note_at(lines: &[String], line: usize, at: usize) -> Option<(f32, usize)> {
    if lines.is_empty() {
        return None;
    }
    let marks = |line: usize| {
        lines[line % lines.len()]
            .split_whitespace()
            .map(|t| mark(t).unwrap_or(Mark::Rest))
    };
    let Some(Mark::Play(value)) = marks(line).nth(at) else {
        return None;
    };
    let held = marks(line)
        .skip(at + 1)
        .chain(marks(line + 1))
        .take_while(|m| *m == Mark::Hold)
        .count();
    Some((value, held + 1))
}

/// 打楽器の列の `step` 番目の強さ。0..1
pub(crate) fn hit_at(lines: &[String], line: usize, step: usize) -> f32 {
    if lines.is_empty() {
        return 0.0;
    }
    lines[line % lines.len()]
        .chars()
        .nth(step)
        .and_then(|c| c.to_digit(10))
        .map_or(0.0, |d| d as f32 / 9.0)
}

pub(crate) fn check_notes(line: &str, len: usize) -> Result<(), String> {
    if let Some(bad) = line.split_whitespace().find(|t| mark(t).is_none()) {
        return Err(format!("「{line}」の {bad} が読めません"));
    }
    check_len(line, line.split_whitespace().count(), len)
}

pub(crate) fn check_hits(line: &str, len: usize) -> Result<(), String> {
    if let Some(bad) = line.chars().find(|c| *c != '.' && !c.is_ascii_digit()) {
        return Err(format!("「{line}」の {bad} が読めません"));
    }
    check_len(line, line.chars().count(), len)
}

fn check_len(line: &str, found: usize, len: usize) -> Result<(), String> {
    if found == len {
        Ok(())
    } else {
        Err(format!(
            "「{line}」は {found} 個です({len} 個にしてください)"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_hold_across_the_bar_line() {
        let lines = ["60 - . 62".to_string(), "- - 64 .".to_string()];
        assert_eq!(note_at(&lines, 0, 0), Some((60.0, 2)));
        assert_eq!(note_at(&lines, 0, 1), None);
        assert_eq!(note_at(&lines, 0, 3), Some((62.0, 3)));
        assert_eq!(note_at(&lines, 3, 2), Some((64.0, 1)));
    }

    #[test]
    fn mistakes_are_found() {
        assert!(check_notes("60 - . x", 4).is_err());
        assert!(check_notes("60 - .", 4).is_err());
        assert!(check_notes("-3 - . 0", 4).is_ok());
        assert!(check_hits("9..5", 4).is_ok());
        assert!(check_hits("9..x", 4).is_err());
    }
}
