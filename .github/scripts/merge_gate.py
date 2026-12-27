"""PR を「自動マージ可」と「要確認」に振り分ける。

人が見ないと決められないものが1つでもあれば「要確認」にし、理由を挙げる。分からないときも「要確認」に倒す。
判断の根拠は docs/design.md §3.12、呼び出しは .github/workflows/gate.yml(main にある版が動くので、
PR の側でこのファイルを緩めても、その PR の判定には効かない)。

    python3 merge_gate.py <入力.json> <出力.md>

入力: {"body": PR の本文, "head": 先頭のコミット, "fork": フォークからの PR か,
       "files": GitHub の pulls/N/files の配列, "checks": {検査の名前: 結論},
       "visual": compare_images.py の visual.json か null,
       "base_dir" / "head_dir": 変更前 / 変更後のファイル一式の置き場所(読むだけで、実行しない)}
標準出力に `auto` か `confirm` を書く。
"""

import difflib
import json
import re
import sys
from pathlib import Path

REQUIRED_CHECKS = ("check", "e2e", "build")

# 自動でよいのは、壊れれば検査が落ち、見た目が変われば画像の比較で分かる所だけ。ここに無いパスは「要確認」にする
AUTOMATIC = (
    "README.md",
    "docs/",
    "assets/shaders/",
    "crates/geom/",
    "crates/gpu/",
    "crates/history/",
    "crates/km/",
    "crates/mix/",
    "crates/paper/",
    "crates/test-engine/tests/",
    "crates/test-studio/tests/",
    "crates/usage-report/",
    "tests/",
)
DOCUMENTS = ("README.md", "docs/")
# 振り分けの決まりと、その材料(検査の結果と画像の比較)を作る所。CI は PR の側の版で動くので、
# 弱めた検査の結果で自分を通せてしまう。アプリの動きが変わらなくても、人が決める
RULES = (".claude/agents/acceptance-reviewer.md", ".github/", "mise.toml", "web/smoke.mjs")
RULES_SECTION = re.compile(r"^## PR の出し方$.*?(?=^## |\Z)", re.S | re.M)

# CI が名前を挙げて回すテスト(mise.toml の test:unit・test:engine・test:e2e)。crates/ の中は、GPU_CRATES のほかはすべて回る
CI_TESTS = (
    "e2e",
    "engine_journal",
    "engine_watercolor",
    "shader_compile",
    "sim_params_layout",
    "studio_draw",
    "studio_operations",
    "studio_video",
    "ui",
)
# mise.toml の test:unit が外す crate。名前を挙げたテストだけが回る
GPU_CRATES = ("test-engine", "test-studio")

# 「要確認」の理由の書き分け。上から順に見る
REASONS = (
    (
        "検査の基準が変わる",
        (".github/", ".claude/", ".cargo/", "CLAUDE.md", "mise.toml", "clippy.toml", "crates/arch-check/", "crates/test-changed/", "crates/test-engine/src/", "crates/test-studio/src/", "tests/common/", "web/smoke.mjs"),
    ),
    (
        "ファイルの形式が変わりうる",
        (
            "crates/work/",
            "crates/journal/",
            "crates/layers/",
            "crates/canvas/",
            "crates/replay/",
            "crates/pigment/",
            "crates/store/",
            "crates/usage/",
            "crates/gpu-wire/",
            "crates/gpu/src/persist.rs",
        ),
    ),
    ("音が変わりうる", ("crates/kasaneoto/", "crates/music/", "crates/synth/", "crates/cue", "crates/studio/src/cues.rs", "assets/music/")),
    ("画面の見た目や操作が変わりうる", ("crates/app/src/ui/", "crates/app/src/lineselect.rs", "crates/keymap/", "web/", "src/")),
    (
        "描き味が変わりうる",
        ("crates/app/", "crates/brush/", "crates/clock/", "crates/lineart/", "crates/params/", "crates/tool/", "assets/presets/"),
    ),
)

SERIALIZED = re.compile(r"[Ss]erde|\bSerialize\b|\bDeserialize\b|\bMAGIC\b|_le_bytes")
# テストを外せる条件つきコンパイル。複数行に分けた属性も `cfg` の語で拾う
CONDITIONAL = re.compile(r"\bcfg(_attr)?\b|\bignore\b")
TEST_START = re.compile(r"cfg\(test\)|#\[test\]")
# 1つのテスト: 説明のコメント、`#[test]` だけの属性、同じ字下げの `}` まで
TEST_FN = re.compile(r"^(?:[ \t]*///.*\n)*([ \t]*)#\[test\]\n\1fn (\w+)\(\) \{\n(?:.*\n)*?\1\}\n", re.M)

COLUMNS = ["何をしたら", "どうなる", "確かめたテスト"]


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


def test_part(path: str, source: str) -> str:
    """ファイルのうちテストの部分。crate の中のファイルは、最初の `cfg(test)` か `#[test]` から後ろ全部"""
    if path.startswith("tests/") or "/tests/" in path or path.endswith("tests.rs"):
        return source
    lines = source.splitlines(keepends=True)
    start = next((i for i, line in enumerate(lines) if TEST_START.search(line)), len(lines))
    return "".join(lines[start:])


def existing_tests_changed(path: str, before: str, after: str) -> bool:
    """新しい名前のテストを足した分を除いても、テストの部分が変わっているか"""
    old, new = test_part(path, before), test_part(path, after)
    known = {m[2] for m in TEST_FN.finditer(old)}
    rest = TEST_FN.sub(lambda m: m[0] if m[2] in known else "", new)
    if not old:  # テストの無かったファイルに初めて足したときの、入れ物の行だけは認める
        return False
    return squeeze(rest) != squeeze(old)


def squeeze(text: str) -> list[str]:
    return [line for line in text.splitlines() if line.strip()]


def content_reasons(files: list[dict], base_dir: Path, head_dir: Path) -> list[str]:
    tests, formats, conditional = [], [], []
    for f in files:
        name, old = f["filename"], f.get("previous_filename") or f["filename"]
        if not name.endswith(".rs"):
            continue
        before = "" if f["status"] == "added" else (base_dir / old).read_text("utf-8")
        after = "" if f["status"] == "removed" else (head_dir / name).read_text("utf-8")
        if existing_tests_changed(name, before, after):
            tests.append(name)
        diff = [line for line in difflib.ndiff(before.splitlines(), after.splitlines()) if line[0] in "+-"]
        if any(SERIALIZED.search(line) for line in diff):
            formats.append(name)
        code = [line for line in diff if "#[cfg(test)]" not in line]
        if any(CONDITIONAL.search(line) for line in code):
            conditional.append(name)
    found = (
        ("既存のテストが変わる", tests),
        ("保存の形式に関わる行が変わる", formats),
        ("条件つきコンパイルかテストの除外が変わる", conditional),
    )
    return [f"{reason}: {summary(names)}" for reason, names in found if names]


def visual_reason(visual: dict | None) -> str | None:
    if not visual or not visual.get("compared"):
        return "main と画像を比べられなかった"
    changed = visual["changed"] + visual["removed"]
    if changed:
        return f"画像が main と変わった({len(changed)} 枚): {summary(changed)}"
    return None


def condition_rows(body: str) -> list[list[str]]:
    """PR 本文の「## 完了条件」の表の行。見出しと区切りも含む"""
    sections = re.findall(r"^#+ *完了条件\s*$(.*?)(?=^#+ |\Z)", body, flags=re.S | re.M)
    lines = [line.strip() for line in sections[0].splitlines() if line.strip()] if len(sections) == 1 else []
    return [[cell.strip() for cell in line.removeprefix("|").removesuffix("|").split("|")] for line in lines]


def table_reasons(rows: list[list[str]]) -> list[str]:
    """読めない行があれば、書きかけとみなす"""
    if len(rows) < 3 or rows[0] != COLUMNS or any(len(row) != 3 or not all(row) for row in rows):
        return ["完了条件の表が無いか、空きや読めない行がある"]
    by_hand = [row for row in rows[2:] if "実機" in "".join(row)]
    return [f"実機で確かめる完了条件が {len(by_hand)} 件ある"] if by_hand else []


def condition_reasons(body: str, head_dir: Path) -> list[str]:
    """完了条件の表が読めて、どの行にも CI で回るテストの名前があるか"""
    rows = condition_rows(body)
    reasons = table_reasons(rows)
    names = test_names(head_dir)
    untested = [row for row in rows[2:] if len(row) == 3 and "実機" not in "".join(row) and not names & set(re.findall(r"`(?:\w+::)*(\w+)`", row[2]))]
    if untested:
        reasons.append(f"テストの名前が書かれていないか、見つからない完了条件が {len(untested)} 件ある")
    return reasons


def test_names(root: Path) -> set[str]:
    """CI で回るテストの名前"""
    named_dirs = [root / "tests", *(root / "crates" / name / "tests" for name in GPU_CRATES)]
    sources = [p for d in named_dirs for name in CI_TESTS if (p := d / f"{name}.rs").is_file()]
    sources += (p for p in (root / "crates").rglob("*.rs") if p.relative_to(root / "crates").parts[0] not in GPU_CRATES)
    return {m[2] for p in sources for m in TEST_FN.finditer(p.read_text("utf-8"))}


def reviewed(body: str, head: str) -> bool:
    """「判定:」の行が1つだけあり、「条件どおり(<今の先頭のコミット>)」か。
    古い報告を消さずに足していることがあるので、「直しが必要」がどこかに残っていれば認めない"""
    verdicts = re.findall(r"^[^\w\n]*判定[::].*$", body, flags=re.M)
    if len(verdicts) != 1 or "直しが必要" in body:
        return False
    found = re.fullmatch(r"判定: 条件どおり[((]`?([0-9a-f]{7,40})`?[))]", verdicts[0].strip())
    return bool(found) and head.startswith(found[1])


def unchanged(body: str, head: str) -> bool:
    """照らし合わせの「動き:」の行が1つだけあり、「変わらない(<今の先頭のコミット>)」か"""
    lines = re.findall(r"^[^\w\n]*動き[::].*$", body, flags=re.M)
    if len(lines) != 1 or not reviewed(body, head):
        return False
    found = re.fullmatch(r"動き: 変わらない[((]`?([0-9a-f]{7,40})`?[))]", lines[0].strip())
    return bool(found) and head.startswith(found[1])


def by_claude(data: dict) -> bool:
    """アプリの動きが変わらない PR か。変わらないなら、人の返事を待たずに Claude がマージする"""
    paths = changed_paths(data)
    body = without_comments(data["body"])
    # 文書だけの PR は照らし合わせを省ける。報告があるなら、それに従う
    if all(p.startswith(DOCUMENTS) for p in paths) and not re.search(r"動き[::]|直しが必要", body):
        return True
    return unchanged(body, data["head"])


def rules_section(root: str) -> list[str]:
    path = Path(root) / "CLAUDE.md"
    return RULES_SECTION.findall(path.read_text("utf-8")) if path.is_file() else []


def changed_paths(data: dict) -> list[str]:
    paths = [f["filename"] for f in data["files"]]
    return paths + [f["previous_filename"] for f in data["files"] if f.get("previous_filename")]


def without_comments(body: str) -> str:
    return re.sub(r"<!--.*?-->", "", (body or "").replace("\r\n", "\n"), flags=re.S)


def decide(data: dict) -> list[str]:
    reasons = ["フォークからの PR"] if data["fork"] else []
    for name in REQUIRED_CHECKS:
        conclusion = data["checks"].get(name)
        if conclusion != "success":
            reasons.append(f"検査 `{name}` が通っていない({conclusion or '結果なし'})")
    paths = changed_paths(data)
    if by_claude(data):
        # 動きが変わらないことは照らし合わせで見ているので、パスや既存のテストの変更では止めない
        rules = [path for path in paths if path.startswith(RULES)]
        if "CLAUDE.md" in paths and rules_section(data["base_dir"]) != rules_section(data["head_dir"]):
            rules.append("CLAUDE.md")
        if rules:
            reasons.append(f"振り分けの決まりか CI が変わる: {summary(rules)}")
        body = without_comments(data["body"])
        # 文書だけの PR は完了条件を省けるが、書いてあれば見る
        if "完了条件" in body or not all(path.startswith(DOCUMENTS) for path in paths):
            reasons += table_reasons(condition_rows(body))
    else:
        body, head_dir = without_comments(data["body"]), Path(data["head_dir"])
        reasons += condition_reasons(body, head_dir)
        if not reviewed(body, data["head"]):
            reasons.append("今のコミットに対する「判定: 条件どおり」(実装していない Claude の照らし合わせ)が無い")
        reasons += path_reasons(paths)
        reasons += content_reasons(data["files"], Path(data["base_dir"]), head_dir)
    if visual := visual_reason(data["visual"]):
        reasons.append(visual)
    return reasons


def summary(names: list[str], limit: int = 4) -> str:
    names = sorted(set(names))
    rest = f" ほか {len(names) - limit} 件" if len(names) > limit else ""
    return "、".join(f"`{n}`" for n in names[:limit]) + rest


def report(reasons: list[str], by_claude: bool) -> str:
    if not reasons and by_claude:
        return "**自動マージ可**\n\nアプリの動きは変わらず、検査もすべて通りました。返事を待たずに Claude がマージします。\n"
    if not reasons:
        return "**自動マージ可**\n\n検査はすべて通りました。アプリの動きが変わりうるので、試用中は返事を待ってマージします。\n"
    lines = "\n".join(f"- {r}" for r in reasons)
    return f"**要確認**\n\n{lines}\n"


def main() -> None:
    source, target = map(Path, sys.argv[1:3])
    data = json.loads(source.read_text("utf-8"))
    reasons = decide(data)
    target.write_text(report(reasons, by_claude(data)), "utf-8")
    print("confirm" if reasons else "auto")


if __name__ == "__main__":
    main()
