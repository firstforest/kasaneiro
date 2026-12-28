"""振り分けと画像の比較の規則のテスト: python3 -m unittest discover -s .github/scripts -p 'test_*.py'"""

import re
import tempfile
import unittest
from pathlib import Path

from compare_images import compare
from merge_gate import CI_TESTS, GPU_CRATES, by_claude, decide, report
from newest_artifact import newest

HEAD = "abc1234def5678"
BODY = """## 完了条件

| 何をしたら | どうなる | 確かめたテスト |
|---|---|---|
| 裏のタブで開く | 起動する | `opens_hidden` |

## 照らし合わせ

判定: 条件どおり(abc1234)
"""
SAME = {"compared": True, "same": 3, "changed": [], "added": [], "removed": []}

E2E = """use common::*;

/// にじむ
#[test]
fn blends() {
    let hue = measure();
    assert!(
        hue > 90.0,
        "{hue}"
    );
}
"""
NEW_TEST = """
/// 裏のタブで開いても起動する
#[test]
fn opens_hidden() {
    assert!(open());
}
"""
GPU = """fn step() -> f32 {
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps() {
        assert_eq!(step(), 1.0);
    }
}
"""


class Case(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for d in ("base", "head"):
            (self.root / d).mkdir()


class Gate(Case):
    def file(self, path, before, after, old_path=None):
        """変更前後の中身を置き、GitHub の files の1件を返す(None = 無い)"""
        old = old_path or path
        for d, name, text in (("base", old, before), ("head", path, after)):
            if text is not None:
                target = self.root / d / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text, "utf-8")
        status = "added" if before is None else "removed" if after is None else "renamed" if old_path else "modified"
        return {"filename": path, "status": status, **({"previous_filename": old_path} if old_path else {})}

    def reasons(self, *files, body=BODY, visual=SAME, fork=False, **checks):
        gpu = self.file("crates/gpu/src/lib.rs", GPU, GPU.replace("1.0\n}", "2.0 / 2.0\n}", 1))
        e2e = self.file("tests/ui.rs", E2E, E2E + NEW_TEST)
        given = {f["filename"]: f for f in (gpu, e2e, *files)}
        # 同じパスを試すファイルは、上で置いた中身を置き直す
        self.rewrite()
        return decide(
            {
                "body": body,
                "head": HEAD,
                "fork": fork,
                "files": list(given.values()),
                "checks": {"check": "success", "e2e": "success", "build": "success", **checks},
                "visual": visual,
                "base_dir": str(self.root / "base"),
                "head_dir": str(self.root / "head"),
            }
        )

    rewrite = staticmethod(lambda: None)

    def change(self, path, before, after, **kw):
        self.rewrite = lambda: self.file(path, before, after)
        found = self.reasons(self.file(path, before, after), **kw)
        self.rewrite = lambda: None
        return found

    def flagged(self, word, found):
        self.assertTrue(any(word in reason for reason in found), found)

    def test_fix_with_new_test_is_automatic(self):
        self.assertEqual(self.reasons(), [])

    def test_new_unit_test_is_automatic(self):
        added = GPU.replace("    #[test]\n", "    #[test]\n    fn more() {\n        assert!(true);\n    }\n\n    #[test]\n")
        self.assertEqual(self.change("crates/gpu/src/lib.rs", GPU, added), [])

    def test_documents_need_no_conditions(self):
        docs = {"filename": "docs/status.md", "status": "modified"}
        data = {"body": "", "head": HEAD, "fork": False, "files": [docs], "visual": SAME, "base_dir": "", "head_dir": ""}
        data["checks"] = dict.fromkeys(("check", "e2e", "build"), "success")
        self.assertEqual(decide(data), [])
        table = BODY.split("## 照らし")[0]
        self.assertEqual(decide({**data, "body": table}), [])
        self.flagged("実機", decide({**data, "body": table.replace("`opens_hidden`", "実機")}))
        self.flagged("完了条件", decide({**data, "body": table.replace("`opens_hidden`", "")}))

    def test_unchanged_behavior(self):
        body = BODY + "動き: 変わらない(abc1234)\n"
        ui = "crates/app/src/ui/tools.rs"
        self.assertEqual(self.change(ui, "// 古い\n", "", body=body), [])
        self.assertEqual(self.change("tests/ui.rs", E2E, "use common::*;\n", body=body), [])
        for path in (
            ".github/scripts/merge_gate.py",
            ".github/workflows/ci.yml",
            ".github/workflows/pages.yml",
            ".claude/agents/acceptance-reviewer.md",
            "mise.toml",
            "web/smoke.mjs",
        ):
            self.flagged("決まり", self.change(path, "a\n", "b\n", body=body))
        claude = "## 概要\n\n古い\n\n## PR の出し方\n\n待つ\n\n## 他\n"
        self.assertEqual(self.change("CLAUDE.md", claude, claude.replace("古い", "新しい"), body=body), [])
        self.flagged("決まり", self.change("CLAUDE.md", claude, claude.replace("待つ", "待たない"), body=body))
        self.flagged("実機", self.reasons(body=body.replace("`opens_hidden`", "実機")))
        self.flagged("完了条件", self.reasons(body=body.replace("## 完了条件", "## 完了条件(実装前)")))
        self.flagged("完了条件", self.reasons(body=body + "\n### 完了条件\n\nなし\n"))
        self.flagged("e2e", self.reasons(body=body, e2e="failure"))
        self.flagged("画像", self.reasons(body=body, visual={**SAME, "changed": ["e2e/a.png"]}))
        for other in (
            body.replace("動き: 変わらない(abc1234)", "動き: 変わらない(0000000)"),
            body.replace("動き: 変わらない(abc1234)", "動き: 変わる"),
            body + "動き: 変わる\n",
            body.replace("条件どおり(abc1234)", "直しが必要"),
        ):
            with self.subTest(other):
                self.flagged("見た目や操作", self.change(ui, "// 古い\n", "", body=other))

    def test_who_merges(self):
        body = BODY + "動き: 変わらない(abc1234)\n"
        code, docs = {"filename": "crates/gpu/src/lib.rs"}, {"filename": "docs/status.md"}
        for text, files, claude in (
            (body, [code], True),
            ("", [docs], True),
            ("判定: 直しが必要", [docs], False),
            (BODY + "動き: 変わる\n", [docs], False),
            (BODY + "動き: 変わらない(0000000)\n", [docs], False),
            (BODY, [code, docs], False),
        ):
            with self.subTest(text):
                comment = report([], by_claude({"body": text, "head": HEAD, "files": files}))
                self.assertEqual("返事を待たずに" in comment, claude)
                self.assertEqual("返事を待ってマージ" in comment, not claude)

    def test_checks_must_pass(self):
        self.flagged("e2e", self.reasons(e2e="failure"))
        self.flagged("build", self.reasons(build=None))
        self.flagged("フォーク", self.reasons(fork=True))

    def test_conditions(self):
        row = "| 裏のタブで開く | 起動する | `opens_hidden` |"
        for word, new in (
            ("空き", ""),
            ("空き", "| 裏のタブで開く | 起動する | |"),
            ("空き", f"{row}\n| 閉じる | 保存する | |"),
            ("空き", f"<!-- {row} -->"),
            ("実機", f"{row}\n閉じる | 保存する | 実機"),
            ("実機", "| 裏のタブで開く | 起動する | `opens_hidden` と実機 |"),
            ("見つからない", "| 裏のタブで開く | 起動する | なし |"),
            ("見つからない", "| 裏のタブで開く | 起動する | `no_such_test` |"),
        ):
            with self.subTest(new):
                self.flagged(word, self.reasons(body=BODY.replace(row, new)))
        with_result = BODY.replace("テスト |\n|---|", "テスト | 結果 |\n|---|---|").replace("`opens_hidden` |", "実機 | 済み |")
        self.flagged("読めない行", self.reasons(body=with_result))
        twice = BODY + "\n" + BODY.split("## 照らし")[0].replace("`opens_hidden`", "実機")
        self.flagged("完了条件", self.reasons(body=twice))

    def test_named_test_must_run_in_ci(self):
        body = BODY.replace("opens_hidden", "only_here")
        for path in ("tests/perf_bench.rs", "tests/new_file.rs", "crates/test-engine/tests/new_file.rs", "crates/test-studio/tests/studio_new.rs", "crates/test-engine/src/lib.rs"):
            with self.subTest(path):
                added = self.file(path, None, NEW_TEST.replace("opens_hidden", "only_here"))
                self.flagged("見つからない", self.reasons(added, body=body))

    def test_ci_tests_match_mise(self):
        mise = (Path(__file__).parents[2] / "mise.toml").read_text("utf-8")
        tasks = re.findall(r'^\[tasks\."test:(?:unit|engine|e2e)"\]$(.*?)(?=^\[|\Z)', mise, flags=re.S | re.M)
        self.assertEqual(len(tasks), 3)
        self.assertEqual(sorted(re.findall(r"--test (\w+)", "".join(tasks))), sorted(CI_TESTS))

    def test_gpu_crates_match_mise(self):
        mise = (Path(__file__).parents[2] / "mise.toml").read_text("utf-8")
        self.assertEqual(sorted(re.findall(r"--exclude (\S+?)[\s\"]", mise)), sorted((*GPU_CRATES, "kasaneiro")))

    def test_skipped_check_is_not_passed(self):
        self.flagged("e2e", self.reasons(e2e="skipped"))

    def test_e2e_check_is_skipped_unless_every_part_passes(self):
        ci = (Path(__file__).parents[2] / ".github/workflows/ci.yml").read_text("utf-8")
        job = re.search(r"^  e2e:\n(.*?)(?=^  \S|\Z)", ci, flags=re.S | re.M)[1]
        keys = dict(re.findall(r"^    ([\w-]+):(.*)$", job, flags=re.M))
        self.assertEqual(keys["needs"].strip(), "e2e-part")
        self.assertNotIn("if", keys)
        self.assertNotIn("continue-on-error", ci)

    def test_ci_runs_every_gpu_test_once(self):
        root = Path(__file__).parents[2]
        mise = (root / "mise.toml").read_text("utf-8")
        tasks = re.findall(r'^\[tasks\."test:(?:engine|e2e)"\]$(.*?)(?=^\[|\Z)', mise, flags=re.S | re.M)
        ci = (root / ".github/workflows/ci.yml").read_text("utf-8")
        self.assertEqual(sorted(re.findall(r"--test (\w+)", ci)), sorted(re.findall(r"--test (\w+)", "".join(tasks))))

    def test_review(self):
        for body in (
            BODY.replace("abc1234", "0000000"),
            BODY.replace("条件どおり(abc1234)", "直しが必要(abc1234)"),
            BODY + "\n判定: 直しが必要(abc1234)\n",
            BODY + "\n**判定: 直しが必要**\n",
            BODY + "\n1. 再判定 : 直しが必要(abc1234)\n",
        ):
            with self.subTest(body[-40:]):
                self.flagged("照らし合わせ", self.reasons(body=body))

    def test_paths_that_need_a_person(self):
        for word, path in (
            ("描き味", "crates/brush/src/lib.rs"),
            ("描き味", "crates/app/src/lib.rs"),
            ("描き味", "crates/tool/src/lib.rs"),
            ("音", "crates/studio/src/cues.rs"),
            ("見た目や操作", "crates/app/src/ui/tools.rs"),
            ("見た目や操作", "src/main.rs"),
            ("形式", "crates/work/src/lib.rs"),
            ("形式", "crates/gpu-wire/src/lib.rs"),
            ("形式", "crates/layers/src/lib.rs"),
            ("形式", "crates/store/src/journals.rs"),
            ("形式", "crates/usage/src/lib.rs"),
            ("基準", ".github/workflows/ci.yml"),
            ("基準", "clippy.toml"),
            ("基準", "crates/gpu/Cargo.toml"),
            ("範囲の外", "crates/new-crate/src/lib.rs"),
        ):
            with self.subTest(path):
                self.flagged(word, self.change(path, "a\n", "b\n"))
        moved = self.file("crates/gpu/src/moved.rs", "a\n", "a\n", old_path="crates/brush/src/lib.rs")
        self.flagged("描き味", self.reasons(moved))
        self.flagged("形式", self.change("crates/gpu/src/x.rs", "a\n", "a\n#[serde(default)]\n"))

    def test_existing_tests_must_stay(self):
        e2e = "tests/e2e.rs"
        for new in (
            E2E.replace("hue > 90.0", "hue > 10.0"),
            E2E.replace("    let hue", "    return;\n    let hue"),
            E2E.replace("    assert!(", "    let hue = 120.0;\n    assert!("),
            E2E.replace("#[test]", "#[cfg(any())]\n#[test]"),
            E2E.replace("#[test]", "#[test]\n#[ignore]"),
            E2E.replace("#[test]", "#[cfg_attr(\n    all(),\n    ignore\n)]\n#[test]"),
            E2E.replace("fn blends", "fn blends_well"),
            "use common::*;\n",
            None,
        ):
            with self.subTest(new):
                self.flagged("既存のテスト", self.change(e2e, E2E, new))
        self.flagged("既存のテスト", self.change("crates/gpu/src/x.rs", GPU, GPU.replace("step(), 1.0", "1.0, 1.0")))
        self.flagged("条件つき", self.change("crates/gpu/src/x.rs", "mod a;\n", "#[cfg(any())]\nmod a;\n"))

    def test_pictures(self):
        self.flagged("比べられなかった", self.reasons(visual=None))
        self.flagged("変わった", self.reasons(visual={**SAME, "changed": ["e2e/a.png"]}))


class Compare(Case):
    def test_compare(self):
        base, head, out = (self.root / n for n in ("base", "head", "out"))
        out.mkdir()
        for d, name, data in [(base, "a", b"1"), (head, "a", b"1"), (base, "b", b"1"), (head, "b", b"2"), (head, "c", b"3")]:
            (d / f"{name}.png").write_bytes(data)
        r = compare(base, head, out)
        self.assertEqual((r["compared"], r["same"], r["changed"], r["added"]), (True, 1, ["b.png"], ["c.png"]))
        self.assertEqual(r["removed"], [])
        self.assertTrue((out / "b.before.png").exists())
        self.assertFalse(compare(self.root / "none", head, out)["compared"])


class NewestArtifact(unittest.TestCase):
    def test_rerun_uses_the_newest_artifact(self):
        # PR 41 の e2e を回し直したときの一覧。古いほうが先に並び、番号も大きい
        before = {"id": 18027405443, "created_at": "2026-12-28T06:16:00Z", "expired": False}
        after = {"id": 18027337173, "created_at": "2026-12-28T06:23:19Z", "expired": False}
        self.assertEqual(newest([before, after]), after["id"])
        self.assertEqual(newest([after, before]), after["id"])
        self.assertEqual(newest([before, {**after, "expired": True}]), before["id"])
        self.assertIsNone(newest([]))


if __name__ == "__main__":
    unittest.main()
