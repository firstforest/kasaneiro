import re
import subprocess
import sys

TOKENS = re.compile(
    r"""
    (?P<raw>b?r(?P<hashes>\#*)".*?"(?P=hashes))
    | (?P<string>b?"(?:\\.|[^"\\])*")
    | (?P<char>b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^'\\\n])')
    | (?P<line>//[^\n]*)
    | (?P<block>/\*.*?\*/)
    """,
    re.S | re.X,
)


def without_comments(source: str) -> str:
    def keep_literals(match: re.Match) -> str:
        return " " if match["line"] or match["block"] else match[0]

    return "".join(TOKENS.sub(keep_literals, source).split())


def git(*args: str) -> str:
    return subprocess.run(["git", *args], capture_output=True, text=True, encoding="utf-8", check=True).stdout


def main() -> int:
    base = sys.argv[1]
    changed = git("diff", "--name-only", "--diff-filter=M", base, "--", "*.rs", "*.wgsl").splitlines()
    altered = []
    for path in changed:
        with open(path, encoding="utf-8") as file:
            if without_comments(git("show", f"{base}:{path}")) != without_comments(file.read()):
                altered.append(path)
    print(f"コメントだけの変更: {len(changed) - len(altered)} / {len(changed)} ファイル")
    for path in altered:
        print(f"コードも変わった: {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
