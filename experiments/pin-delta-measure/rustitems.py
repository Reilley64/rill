"""Split a Rust test file into top-level items (fn, const, static, struct, ...) by brace matching that skips strings, raw strings, comments and chars."""
import re
def skip(text, i):
    """If a string/comment/char literal starts at i, return the index after it, else i."""
    c = text[i]
    if text.startswith("//", i):
        j = text.find("\n", i); return len(text) if j < 0 else j
    if text.startswith("/*", i):
        j = text.find("*/", i); return len(text) if j < 0 else j + 2
    m = re.compile(r'b?r(#*)"').match(text, i)
    if m:
        end = text.find('"' + m.group(1), m.end()); return len(text) if end < 0 else end + 1 + len(m.group(1))
    if c == '"' or text.startswith('b"', i):
        j = i + (2 if c == "b" else 1)
        while j < len(text) and text[j] != '"':
            j += 2 if text[j] == "\\" else 1
        return j + 1
    m = re.compile(r"'(?:\\.[^']*|[^\\'])'").match(text, i)
    if m: return m.end()
    return i
def items(text):
    out = []; depth = 0; i = 0; start = 0; n = len(text)
    while i < n:
        j = skip(text, i)
        if j != i: i = j; continue
        c = text[i]
        if c in "{[(": depth += 1
        elif c in "}])":
            depth -= 1
            if depth == 0 and c == "}":
                out.append((start, i + 1)); start = i + 1
        elif c == ";" and depth == 0:
            out.append((start, i + 1)); start = i + 1
        i += 1
    res = []
    for s, e in out:
        head = text[s:e].lstrip()
        m = re.search(r"\b(fn|const|static|struct|enum|type|impl|mod|use)\s+(?:&\w+\s+)?([A-Za-z_][A-Za-z0-9_]*)", re.sub(r"(?s)(?://[^\n]*|#\[[^\]]*\])", " ", head))
        res.append((s, e, m.group(1) if m else "?", m.group(2) if m else ""))
    return res
