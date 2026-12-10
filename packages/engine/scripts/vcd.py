"""The logic.vcd the decode scripts read."""

from pathlib import Path


def read_vcd(path):
    """`{(part, pin): [(t_ps, high)]}`, the initial level at time 0 first."""
    tokens = Path(path).read_text().split()
    names = {}
    out = {}
    scope = None
    at = 0
    k = 0
    while k < len(tokens):
        token = tokens[k]
        if token == "$scope":
            scope = tokens[k + 2]
            k += 4
        elif token == "$upscope":
            k += 2
        elif token == "$var":
            names[tokens[k + 3]] = (scope, tokens[k + 4])
            k += 6
        elif token == "$timescale":
            # A capture in any other unit would shift every edge. The checkers refuse it.
            if tokens[k + 1 : k + 3] != ["1", "ps"]:
                raise SystemExit("the timescale is 1 ps")
            k = tokens.index("$end", k) + 1
        elif token in ("$enddefinitions", "$dumpvars", "$end"):
            k += 1
        elif token.startswith("#"):
            at = int(token[1:])
            k += 1
        else:
            out.setdefault(names[token[1:]], []).append((at, token[0] == "1"))
            k += 1
    return out
