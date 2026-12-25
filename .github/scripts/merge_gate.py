"""PR を「自動マージ可」と「要確認」に振り分ける。

人が見ないと決められないものが1つでもあれば「要確認」にし、理由を挙げる。分からないときも「要確認」に倒す。
判断の根拠は docs/design.md §3.12、呼び出しは .github/workflows/gate.yml(main にある版が動くので、
PR の側でこのファイルを緩めても、その PR の判定には効かない)。

    python3 merge_gate.py <入力.json> <出力.md>

入力: {"body": PR の本文, "head": 先頭のコミット, "files": GitHub の pulls/N/files の配列, "checks": {検査の名前: 結論},
       "visual": compare_images.py の visual.json か null, "fork": フォークからの PR か,
       "base_dir": 差分の元になったコミットのファイル一式の置き場所}
標準出力に `auto` か `confirm` を書く。
"""

import json
import re
import sys
from pathlib import Path

REQUIRED_CHECKS = ("check", "e2e", "build")

# 自動でよいのは、壊れれば検査が落ち、見た目が変われば画像の比較で分かる所だけ。ここに無いパスは「要確認」にする
AUTOMATIC = (
    "README.md",
    "Cargo.lock",
    "docs/",
    "assets/shaders/",
    "crates/geom/",
    "crates/gpu/",
    "crates/gpu-wire/",
    "crates/history/",
    "crates/km/",
    "crates/mix/",
    "crates/paper/",
    "crates/store/",
    "crates/usage/",
    "crates/usage-report/",
    "crates/video/",
    "crates/app/src/capture.rs",
    "crates/app/src/usage_log.rs",
    "src/",
    "tests/",
)

# 「要確認」の理由の書き分け。どれにも当たらないパスは「自動でよい範囲の外」とだけ書く
REASONS = (
    (
        "検査の基準が変わる",
        (".github/", ".claude/", ".cargo/", "CLAUDE.md", "mise.toml", "clippy.toml", "crates/arch-check/", "tests/common/", "web/smoke.mjs"),
    ),
    (
        "ファイルの形式が変わりうる",
        ("crates/work/", "crates/journal/", "crates/layers/", "crates/canvas/", "crates/replay/", "crates/pigment/"),
    ),
    ("音が変わりうる", ("crates/kasaneoto/", "crates/music/", "crates/synth/", "crates/cue", "crates/app/src/cues.rs", "assets/music/")),
    ("画面の見た目や操作が変わりうる", ("crates/app/src/ui/", "crates/app/src/lineselect.rs", "crates/keymap/", "web/")),
    (
        "描き味が変わりうる",
        ("crates/app/", "crates/brush/", "crates/clock/", "crates/lineart/", "crates/params/", "crates/tool/", "assets/presets/"),
    ),
)

SERIALIZED = re.compile(r"[Ss]erde|\bSerialize\b|\bDeserialize\b|\bMAGIC\b|_le_bytes")
IGNORED = re.compile(r"#\[(cfg_attr\(.*)?ignore")
HUNK = re.compile(r"^@@ -(\d+)")


def path_reason(path: str) -> str | None:
    if path.endswith("Cargo.toml"):
        return "検査の基準が変わる"
    for reason, prefixes in REASONS:
        if path.startswith(prefixes):
            return reason
    return None if path.startswith(AUTOMATIC) else "自動でよい範囲の外"


def path_reasons(paths: list[str]) -> list[str]:
    grouped: dict[str, list[str]] = {}
    for path in paths:
        if reason := path_reason(path):
            grouped.setdefault(reason, []).append(path)
    return [f"{reason}: {summary(hit)}" for reason, hit in grouped.items()]


def changed_lines(patch: str) -> tuple[list[tuple[int, str]], list[str]]:
    """消した行(元のファイルでの行番号つき)と、足した行"""
    removed, added, number = [], [], 0
    for line in patch.splitlines():
        if start := HUNK.match(line):
            number = int(start[1])
        elif line.startswith("-"):
            removed.append((number, line[1:]))
            number += 1
        elif line.startswith("+"):
            added.append(line[1:])
        elif not line.startswith("\\"):  # 「\ No newline at end of file」は行に数えない
            number += 1
    return removed, added


def tests_start(path: str, base_dir: Path) -> float:
    """元のファイルで、テストが始まる行。`#[cfg(test)]` から後ろは全部テストとみなす"""
    if path.startswith("tests/") or "/tests/" in path or path.endswith("tests.rs"):
        return 0
    source = base_dir / path
    if not source.is_file():
        return 0  # 元が読めないときは、消した行をテストとみなす側に倒す
    for number, line in enumerate(source.read_text("utf-8").splitlines(), 1):
        if "cfg(test)" in line or "#[test]" in line:
            return number
    return float("inf")


def content_reasons(files: list[dict], base_dir: Path) -> list[str]:
    tests, formats, unread = [], [], []
    for f in files:
        name, old = f["filename"], f.get("previous_filename") or f["filename"]
        if not name.endswith(".rs"):
            continue
        patch = f.get("patch")
        if patch is None:  # 大きすぎる差分は GitHub が本文を返さない
            if f.get("changes", 0) > 0:
                unread.append(name)
            continue
        removed, added = changed_lines(patch)
        start = tests_start(old, base_dir) if removed else 0
        if any(number >= start for number, _ in removed) or any(IGNORED.search(line) for line in added):
            tests.append(name)
        if any(SERIALIZED.search(line) for line in [text for _, text in removed] + added):
            formats.append(name)
    found = (("既存のテストが変わる", tests), ("保存の形式に関わる行が変わる", formats), ("差分が大きく読めない", unread))
    return [f"{reason}: {summary(names)}" for reason, names in found if names]


def visual_reason(visual: dict | None) -> str | None:
    if not visual or not visual.get("compared"):
        return "main と画像を比べられなかった"
    changed = visual["changed"] + visual["removed"]
    if changed:
        return f"画像が main と変わった({len(changed)} 枚): {summary(changed)}"
    return None


def conditions(body: str) -> list[list[str]]:
    """PR 本文の「## 完了条件」の表の行(すべて空の行は除く)"""
    section = re.search(r"^## 完了条件\s*$(.*?)(?=^## |\Z)", without_comments(body), flags=re.S | re.M)
    if not section:
        return []
    lines = [line.strip() for line in section[1].splitlines() if line.strip().startswith("|")][2:]
    rows = [[cell.strip() for cell in line.removeprefix("|").removesuffix("|").split("|")] for line in lines]
    return [row for row in rows if any(row)]


def reviewed(body: str, head: str) -> bool:
    """「判定: 条件どおり(<コミット>)」が、今の先頭のコミットを指しているか"""
    found = re.search(r"^判定: 条件どおり[((]`?([0-9a-f]{7,40})`?[))]", without_comments(body), flags=re.M)
    return bool(found) and head.startswith(found[1])


def without_comments(body: str) -> str:
    return re.sub(r"<!--.*?-->", "", (body or "").replace("\r\n", "\n"), flags=re.S)


def decide(data: dict) -> list[str]:
    reasons = ["フォークからの PR"] if data["fork"] else []
    for name in REQUIRED_CHECKS:
        conclusion = data["checks"].get(name)
        if conclusion != "success":
            reasons.append(f"検査 `{name}` が通っていない({conclusion or '結果なし'})")
    rows = conditions(data["body"])
    if not rows or any(len(row) < 3 or not all(row) for row in rows):
        reasons.append("完了条件か、それを確かめたテストに空きがある")
    if by_hand := [row for row in rows if "実機" in row[-1]]:
        reasons.append(f"実機で確かめる完了条件が {len(by_hand)} 件ある")
    if not reviewed(data["body"], data["head"]):
        reasons.append("今のコミットに対する「判定: 条件どおり」(実装していない Claude の照らし合わせ)が無い")
    paths = [f["filename"] for f in data["files"]]
    paths += [f["previous_filename"] for f in data["files"] if f.get("previous_filename")]
    reasons += path_reasons(paths)
    reasons += content_reasons(data["files"], Path(data["base_dir"]))
    if visual := visual_reason(data["visual"]):
        reasons.append(visual)
    return reasons


def summary(names: list[str], limit: int = 4) -> str:
    names = sorted(set(names))
    rest = f" ほか {len(names) - limit} 件" if len(names) > limit else ""
    return "、".join(f"`{n}`" for n in names[:limit]) + rest


def report(reasons: list[str]) -> str:
    if not reasons:
        return "**自動マージ可**\n\n検査はすべて通り、人が確かめる必要のある変更は見つかりませんでした。\n"
    lines = "\n".join(f"- {r}" for r in reasons)
    return f"**要確認**\n\n{lines}\n"


def main() -> None:
    source, target = map(Path, sys.argv[1:3])
    reasons = decide(json.loads(source.read_text("utf-8")))
    target.write_text(report(reasons), "utf-8")
    print("confirm" if reasons else "auto")


if __name__ == "__main__":
    main()
