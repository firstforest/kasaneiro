"""振り分けと画像の比較の規則のテスト: python3 -m unittest discover -s .github/scripts -p 'test_*.py'"""

import tempfile
import unittest
from pathlib import Path

from compare_images import compare
from merge_gate import decide

HEAD = "abc1234def5678"
BODY = """## 完了条件

| 何をしたら | どうなる | 確かめたテスト |
|---|---|---|
| 裏のタブで開く | 起動する | `opens_hidden` |

## 照らし合わせ

判定: 条件どおり(abc1234)
"""
SAME = {"compared": True, "same": 3, "changed": [], "added": [], "removed": []}


def rs(name, patch, status="modified"):
    return {"filename": name, "status": status, "patch": patch, "changes": 1}


def reasons(files=(), body=BODY, visual=SAME, fork=False, base_dir="/none", **checks):
    checks = {"check": "success", "e2e": "success", "build": "success", **checks}
    return decide({"body": body, "head": HEAD, "files": list(files), "checks": checks, "visual": visual, "fork": fork, "base_dir": base_dir})


class Gate(unittest.TestCase):
    def flagged(self, word, **kw):
        found = reasons(**kw)
        self.assertEqual(len(found), 1, found)
        self.assertIn(word, found[0])

    def test_plain_fix_with_new_test_is_automatic(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp, "crates/store/src/lib.rs")
            source.parent.mkdir(parents=True)
            source.write_text("fn a() {}\nold()\n#[cfg(test)]\nmod tests {\nassert!(\nx < 1.0,\n);\n}\n")
            fix = rs("crates/store/src/lib.rs", "@@ -1,2 +1,2 @@\n fn a() {}\n-old()\n+new()")
            added = rs("tests/e2e_ui.rs", "@@ -9,0 +10,2 @@\n+#[test]\n+assert!(x);")
            self.assertEqual(reasons([fix, added], base_dir=tmp), [])
            loose = rs("crates/store/src/lib.rs", "@@ -5,2 +5,2 @@\n assert!(\n-x < 1.0,\n+x < 9.0,")
            self.flagged("テスト", files=[loose], base_dir=tmp)

    def test_fork(self):
        self.flagged("フォーク", fork=True)

    def test_checks_must_pass(self):
        self.flagged("e2e", e2e="failure")
        self.flagged("build", build=None)

    def test_conditions_must_be_filled(self):
        self.flagged("完了条件", body=BODY.replace("`opens_hidden`", ""))
        self.flagged("完了条件", body=BODY.replace("| 裏の", "<!-- | 裏の").replace("hidden` |", "hidden` | -->"))

    def test_every_row_must_be_filled(self):
        self.flagged("完了条件", body=BODY.replace("## 照らし", "| 閉じる | 保存する | |\n\n## 照らし").replace("|\n\n|", "|\n|"))

    def test_condition_checked_by_hand(self):
        self.flagged("実機", body=BODY.replace("`opens_hidden`", "実機"))

    def test_review_must_be_for_current_head(self):
        self.flagged("判定", body=BODY.replace("abc1234", "0000000"))
        self.flagged("判定", body=BODY.replace("判定: 条件どおり", "判定: 直しが必要"))

    def test_changes_that_need_a_person(self):
        self.flagged("描き味", files=[rs("crates/brush/src/lib.rs", "+x")])
        self.flagged("形式", files=[rs("crates/work/src/lib.rs", "+x")])
        self.flagged("基準", files=[rs(".github/workflows/ci.yml", "+x")])
        for word, path in (
            ("描き味", "crates/app/src/lib.rs"),
            ("描き味", "crates/tool/src/lib.rs"),
            ("音", "crates/app/src/cues.rs"),
            ("見た目や操作", "crates/app/src/lineselect.rs"),
            ("形式", "crates/layers/src/lib.rs"),
            ("基準", "clippy.toml"),
            ("基準", "crates/gpu/Cargo.toml"),
            ("範囲の外", "crates/new-crate/src/lib.rs"),
        ):
            self.flagged(word, files=[rs(path, "+x")])
        self.flagged("形式", files=[rs("crates/store/src/journals.rs", "+#[serde(default)]")])
        moved = {**rs("crates/gpu/src/moved.rs", "", "renamed"), "previous_filename": "crates/brush/src/lib.rs"}
        self.flagged("描き味", files=[moved])

    def test_loosened_tests(self):
        self.flagged("テスト", files=[rs("tests/e2e_watercolor.rs", "@@ -84,2 +84,2 @@\n assert!(\n-h > 90.0,\n+h > 10.0,")])
        self.flagged("テスト", files=[rs("tests/e2e_ui.rs", "+#[ignore]")])
        self.flagged("テスト", files=[rs("crates/store/src/lib.rs", "-    assert_eq!(a, b);")])
        self.flagged("読めない", files=[{"filename": "crates/gpu/src/lib.rs", "status": "modified", "changes": 9000}])

    def test_pictures(self):
        self.flagged("比べられなかった", visual=None)
        self.flagged("変わった", visual={**SAME, "changed": ["e2e/a.png"]})


class Compare(unittest.TestCase):
    def test_compare(self):
        with tempfile.TemporaryDirectory() as tmp:
            base, head, out = (Path(tmp, n) for n in ("base", "head", "out"))
            for d in (base, head, out):
                d.mkdir()
            (base / "e2e").mkdir()
            (base / "e2e/ui-restore.png").write_bytes(b"clock")
            for d, name, data in [(base, "a", b"1"), (head, "a", b"1"), (base, "b", b"1"), (head, "b", b"2"), (head, "c", b"3")]:
                (d / f"{name}.png").write_bytes(data)
            r = compare(base, head, out)
            self.assertEqual((r["compared"], r["same"], r["changed"], r["added"]), (True, 1, ["b.png"], ["c.png"]))
            self.assertEqual(r["removed"], [])
            self.assertTrue((out / "b.before.png").exists())
            self.assertFalse(compare(out / "none", head, out)["compared"])


if __name__ == "__main__":
    unittest.main()
