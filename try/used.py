"""Prints the id of every part the scenes use, the parts inside them too."""

import re
import sys
from pathlib import Path

parts, scenes = Path(sys.argv[1]), sys.argv[2:]
todo = {t for scene in scenes for t in re.findall(r'"type": "([a-z0-9-]+)"', Path(scene).read_text())}
done: set[str] = set()
while todo:
    part = todo.pop()
    done.add(part)
    text = (parts / part / "part.jsonc").read_text()
    inside = set(re.findall(r'"type": "([a-z0-9-]+)"', text))
    todo |= {t for t in inside if (parts / t).is_dir()} - done
print(*sorted(done))
