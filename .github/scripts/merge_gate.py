"""PR を「自動マージ可」と「要確認」に振り分ける。

人が見ないと決められないものが1つでもあれば「要確認」にし、理由を挙げる。分からないときも「要確認」に倒す。
判断の根拠は docs/design.md §3.12、呼び出しは .github/workflows/gate.yml(main にある版が動くので、
PR の側でこのファイルを緩めても、その PR の判定には効かない)。

    python3 merge_gate.py <入力.json> <出力.md>

入力: {"body": PR の本文, "head": 先頭のコミット, "files": GitHub の pulls/N/files の配列, "checks": {検査の名前: 結論},
       "visual": compare_images.py の visual.json か null}
標準出力に `auto` か `confirm` を書く。
"""

import json
import re
import sys
from pathlib import Path

REQUIRED_CHECKS = ("check", "e2e", "build")

# (理由, 当てはまるパスの先頭)。画像の比較では分からないものだけを挙げる
PATH_RULES = (
    (
        "検査の基準が変わる",
        (".github/", ".claude/", "CLAUDE.md", "mise.toml", "Cargo.toml", "crates/arch-check/", "tests/common/", "web/smoke.mjs"),
    ),
    ("ファイルの形式が変わりうる", ("crates/work/", "crates/journal/")),
    (
        "描き味が変わりうる",
        (
            "crates/app/src/input.rs",
            "crates/brush/",
            "crates/clock/",
            "crates/keymap/",
            "crates/lineart/",
            "crates/params/",
            "assets/presets/",
        ),
    ),
    ("音が変わりうる", ("crates/kasaneoto/", "crates/music/", "crates/synth/", "crates/cue", "assets/music/")),
    ("画面の見た目や操作が変わりうる", ("crates/app/src/ui/", "web/")),
)

ASSERTION = re.compile(r"#\[test\]|\bassert\w*!|\bpanic!|\.expect\(|\bconst\b")
IGNORED = re.compile(r"#\[(cfg_attr\(.*)?ignore")


def path_reasons(paths: list[str]) -> list[str]:
    reasons = []
    for reason, prefixes in PATH_RULES:
        hit = [p for p in paths if p.startswith(prefixes)]
        if hit:
            reasons.append(f"{reason}: {summary(hit)}")
    return reasons


def loosened_tests(files: list[dict]) -> list[str]:
    """既存のテストの判定を消した・書き換えた・飛ばすようにしたファイル"""
    hit = []
    for f in files:
        name = f["filename"]
        if not name.endswith(".rs"):
            continue
        in_tests = name.startswith("tests/") or "/tests/" in name
        if in_tests and f["status"] in ("removed", "renamed"):
            hit.append(name)
            continue
        patch = f.get("patch")
        if patch is None:  # 大きすぎる差分は GitHub が本文を返さない
            if f.get("changes", 0) > 0:
                hit.append(f"{name}(差分が大きく読めない)")
            continue
        lines = patch.splitlines()
        removed = [line[1:] for line in lines if line.startswith("-")]
        added = [line[1:] for line in lines if line.startswith("+")]
        test_attr = "#[test]" in "".join(removed) or any("assert" in line for line in removed)
        changed = any(ASSERTION.search(line) for line in removed) if in_tests else test_attr
        if changed or any(IGNORED.search(line) for line in added):
            hit.append(name)
    return hit


def visual_reason(visual: dict | None) -> str | None:
    if not visual or not visual.get("compared"):
        return "main と画像を比べられなかった"
    changed = visual["changed"] + visual["removed"]
    if changed:
        return f"画像が main と変わった({len(changed)} 枚): {summary(changed)}"
    return None


def conditions(body: str) -> list[str]:
    """PR 本文の「## 完了条件」の表の、埋まっている行"""
    body = without_comments(body)
    section = re.search(r"^## 完了条件\s*$(.*?)(?=^## |\Z)", body, flags=re.S | re.M)
    if not section:
        return []
    rows = [line for line in section[1].splitlines() if line.strip().startswith("|")][2:]
    return [r for r in rows if all(c.strip() for c in r.strip().strip("|").split("|"))]


def reviewed(body: str, head: str) -> bool:
    """「判定: 条件どおり(<コミット>)」が、今の先頭のコミットを指しているか"""
    found = re.search(r"^判定: 条件どおり[((]`?([0-9a-f]{7,40})`?[))]", without_comments(body), flags=re.M)
    return bool(found) and head.startswith(found[1])


def without_comments(body: str) -> str:
    return re.sub(r"<!--.*?-->", "", (body or "").replace("\r\n", "\n"), flags=re.S)


def decide(data: dict) -> list[str]:
    reasons = []
    for name in REQUIRED_CHECKS:
        conclusion = data["checks"].get(name)
        if conclusion != "success":
            reasons.append(f"検査 `{name}` が通っていない({conclusion or '結果なし'})")
    rows = conditions(data["body"])
    if not rows:
        reasons.append("完了条件と、それを確かめたテストが書かれていない")
    if by_hand := [r for r in rows if "実機" in r.strip().strip("|").split("|")[-1]]:
        reasons.append(f"実機で確かめる完了条件が {len(by_hand)} 件ある")
    if not reviewed(data["body"], data["head"]):
        reasons.append("今のコミットに対する「判定: 条件どおり」(実装していない Claude の照らし合わせ)が無い")
    paths = [f["filename"] for f in data["files"]]
    paths += [f["previous_filename"] for f in data["files"] if f.get("previous_filename")]
    reasons += path_reasons(paths)
    if loosened := loosened_tests(data["files"]):
        reasons.append(f"既存のテストの判定が変わる: {summary(loosened)}")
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
