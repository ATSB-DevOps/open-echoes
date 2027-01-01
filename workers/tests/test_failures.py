"""The API keeps only sentences that stand in its list, so every sentence that the worker can give has to be there."""

import ast
import re
from pathlib import Path

ROOT = Path(__file__).parents[2]
LIST = ROOT / "crates/api/assets/failures.txt"


def constants(tree: ast.Module) -> dict[str, str]:
    return {
        n.targets[0].id: n.value.value
        for n in tree.body
        if isinstance(n, ast.Assign) and isinstance(n.targets[0], ast.Name) and isinstance(n.value, ast.Constant) and isinstance(n.value.value, str)
    }


def test_every_reason_that_the_worker_gives_is_on_the_list_of_the_api():
    known = {tuple(line.split(" ", 1)) for line in LIST.read_text(encoding="utf-8").splitlines() if not line.startswith("#")}
    said, passed_on = set(), 0
    for path in sorted((ROOT / "workers/echoes_worker").rglob("*.py")):
        tree = ast.parse(path.read_text(encoding="utf-8"))
        names = constants(tree)
        for call in ast.walk(tree):
            if not (isinstance(call, ast.Call) and isinstance(call.func, ast.Name) and call.func.id == "JobError"):
                continue
            if len(call.args) < 2 or not isinstance(call.args[0], ast.Constant):
                passed_on += 1  # from the API itself, or from the sandbox, which uses the ones below
                continue
            text = call.args[1]
            if isinstance(text, ast.JoinedStr):
                text = "".join(p.value if isinstance(p, ast.Constant) else "#" for p in text.values)
            else:
                text = names[text.id] if isinstance(text, ast.Name) else text.value
            said.add((call.args[0].value, re.sub(r"\s+", " ", text)))
    assert len(said) > 40 and passed_on < 10
    assert not said - known, "add them to crates/api/assets/failures.txt, and their Malay to web/src/lib/format.ts"
