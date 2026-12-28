"""GitHub の成果物の一覧から、いちばん新しいものの番号を選ぶ。

    gh api .../actions/runs/N/artifacts?name=<名前> | python3 newest_artifact.py

ジョブを回し直すと、同じ実行に同じ名前の成果物が並ぶ。一覧の順も番号の大小も新しさの順ではなく、
`gh run download --name` は一覧の先頭を取るので、作られた時刻で選ぶ。
標準出力に番号を書く。使えるものが無ければ何も書かない。
"""

import json
import sys


def newest(artifacts: list[dict]) -> int | None:
    alive = [artifact for artifact in artifacts if not artifact["expired"]]
    return max(alive, key=lambda artifact: artifact["created_at"])["id"] if alive else None


if __name__ == "__main__":
    if found := newest(json.load(sys.stdin)["artifacts"]):
        print(found)
