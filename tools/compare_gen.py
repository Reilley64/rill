"""The generated half of the compare:programs corpus.

Every program is one row of tests/compare/seeds.tsv: a family and its fixed parameters, so the
set is committed data, deterministic, and auditable, not thousands of generated files. The
families are ports of the generators the reviews wrote (their provenance is each family's
docstring); the random genome keeps the reviewer's generator verbatim over a small fixed seed
list, because its families, not its random search, found the losses.

    budget   ci-2jku5's probe-budget shapes (gen.S), the directed families of the first review
    genome   ci-vubhy's search/gen.py Prog, verbatim, over fixed seeds and sizes
    fams1/2/4  ci-vubhy's search/fam1.py, fam2.py and fam4.py directed shapes
    deadarm  ci-vjyzc's fuzz.py bool matches with a wildcard arm
    iu3rx    ci-iu3rx's budget/gen.py directed families (ticket, flat2, ifscompare, guardedlit)

programs(seeds, workdir) writes every generated program under workdir and returns one staging
spec per program in the form cost.corpus_programs uses.
"""
import random
import shutil
from pathlib import Path


class Failure(Exception):
    pass


# --------------------------------------------------------------------------- genome (ci-vubhy search/gen.py, verbatim)

TEXT_L = (1, 8, 40, 100, 300, 1000, 4000)
PATH_M = (1, 2, 4, 8, 12, 20, 30)
NESTS = ("if", "ifelse", "text", "i32m", "boolm", "enum", "opt", "tmpres", "tmpopt", "while", "fieldif", "textfield")
FLATS = ("if", "ifelse", "bm", "cmp", "same", "field", "tmp", "ifret", "bmval", "ifnot", "elseif")
VALUES = ("alias", "ref", "copy", "aliasmix", "strlocal")


class Prog:
    def __init__(self, seed, profile=None):
        self.r = random.Random(seed)
        self.params = []      # (name, type)
        self.types = []
        self.pre = []
        self.imports = set()
        self.counter = 0
        self.slots = []       # each slot: (kind, list reference inserted in body)
        self.bools = []
        self.maxpath = 0
        self.profile = dict(profile or {})
        r = self.r
        for key in ("depth", "values", "slots", "text", "path", "order", "value_at"):
            if isinstance(self.profile.get(key), list):
                self.profile[key] = r.choice(self.profile[key])
        for key in ("nests", "flats", "vals"):
            v = self.profile.get(key)
            if v and isinstance(v[0], list):
                self.profile[key] = r.choice(v)
        self.order = self.profile.get("order") or r.choice(("asc", "desc", "shuf"))
        self.depth_goal = self.profile.get("depth", r.choice((0, 1, 2, 3, 5, 8, 12, 16)))
        self.nvalues = self.profile.get("values", r.choice((0, 1, 2, 4, 8, 16, 32, 64)))
        self.nslots = self.profile.get("slots", r.choice((1, 1, 2, 3, 5)))
        self.nest_kinds = self.profile.get("nests") or r.sample(NESTS, r.randint(1, 4))
        self.flat_kinds = self.profile.get("flats") or r.sample(FLATS, r.randint(1, 3))
        self.value_kinds = self.profile.get("vals") or r.sample(VALUES, r.randint(1, 3))
        self.text_l = self.profile.get("text", r.choice(TEXT_L))
        self.path_m = self.profile.get("path", r.choice(PATH_M))
        self.value_at = self.profile.get("value_at") or r.choice(("top", "spread", "inner"))
        self.called = self.profile.get("called", r.random() < 0.15)
        self.body = self.block(0)

    def fresh(self, prefix):
        self.counter += 1
        return f"{prefix}{self.counter}"

    def param(self, prefix, ty):
        name = self.fresh(prefix)
        self.params.append((name, ty))
        return name

    def rtype(self, m):
        if m > self.maxpath:
            for i in range(self.maxpath, m):
                inner = "i32" if i == 0 else f"R{i-1}"
                self.types.append(f"type R{i} = {{ v: {inner}; on: bool; w: i32 }};")
            self.maxpath = m
        return f"R{m-1}"

    def value(self):
        r = self.r
        kind = r.choice(self.value_kinds)
        m = max(1, self.path_m if r.random() < 0.7 else r.choice(PATH_M))
        if kind == "alias":
            p = self.param("r", self.rtype(m))
            v = self.fresh("v")
            return [f"let {v} = &{p}{'.v' * m};"], [f"total = total + *{v};"]
        if kind == "aliasmix":
            p = self.param("r", self.rtype(m))
            out, post = [], []
            for j in range(r.choice((2, 3, 5))):
                d = r.randint(1, m)
                v = self.fresh("v")
                out.append(f"let {v} = &{p}{'.v' * m};" if d == m else f"let {v} = &{p}{'.v' * d}.w;")
                post.append(f"total = total + *{v};")
            return out, post
        if kind == "ref":
            if not self.bools or r.random() < 0.3:
                self.bools.append(self.param("z", "bool"))
            return [f"let {self.fresh('c')} = &{r.choice(self.bools)};"], []
        if kind == "copy":
            if not self.bools or r.random() < 0.3:
                self.bools.append(self.param("z", "bool"))
            return [f"let {self.fresh('c')} = {r.choice(self.bools)};"], []
        if kind == "strlocal":
            v = self.fresh("t")
            return [f'let {v} = "{"y" * min(self.text_l, 200)}{self.counter}";', f"let {self.fresh('u')} = &{v};"], []
        raise AssertionError(kind)

    def values(self, count):
        out, post = [], []
        for _ in range(count):
            a, b = self.value()
            out += a
            post += b
        return out, post

    def slot(self):
        s = {"kind": self.r.choice(self.flat_kinds), "items": []}
        self.slots.append(s)
        return s

    def nest(self, inner):
        r = self.r
        kind = r.choice(self.nest_kinds)
        if kind == "if":
            return [f"if ({self.param('q', 'bool')}) {{", inner, "}"]
        if kind == "ifelse":
            return [f"if ({self.param('q', 'bool')}) {{", inner, "} else { total = total + 2i32; }"]
        if kind == "text":
            s = self.param("s", "&string")
            return [f'match ({s}) {{ "{"x" * self.text_l}{self.counter}" => {{', inner, "}, _ => { total = 1i32; } };"]
        if kind == "textfield":
            s = self.param("s", "&string")
            return [f'match ({s}) {{ "{"x" * self.text_l}a{self.counter}" => {{ total = 3i32; }}, "{"x" * self.text_l}b{self.counter}" => {{', inner, "}, _ => { total = 1i32; } };"]
        if kind == "i32m":
            x = self.param("x", "i32")
            return [f"match ({x}) {{ {self.counter}i32 => {{", inner, "}, _ => { total = 1i32; } };"]
        if kind == "boolm":
            return [f"match ({self.param('q', 'bool')}) {{ true => {{", inner, "}, false => { total = 2i32; } };"]
        if kind == "enum":
            if "enum Shape { A(i32), B(i32), C }" not in self.types:
                self.types.append("enum Shape { A(i32), B(i32), C }")
            e = self.param("e", "Shape")
            v = self.fresh("ev")
            return [f"match ({e}) {{ Shape.A({v}) => {{ total = total + {v};", inner, f"}}, Shape.B({v}) => {{ total = {v}; }}, Shape.C => {{ total = 0i32; }} }};"]
        if kind == "opt":
            self.imports.add("import std::option::Option;")
            o = self.param("o", "Option<i32>")
            v = self.fresh("ov")
            return [f"match ({o}) {{ Option.Some({v}) => {{ total = total + {v};", inner, "}, Option.None => { total = 2i32; } };"]
        if kind == "tmpres":
            self.imports.add("import std::{Result, Err};")
            self.pre.append("function get(x: i32): Result<i32> { return Result.Ok(x); }")
            v = self.fresh("gv")
            return [f"match (get(total)) {{ Result.Ok({v}) => {{ total = total + {v};", inner, "}, Result.Err(_) => { total = 2i32; } };"]
        if kind == "tmpopt":
            self.imports.add("import std::option::Option;")
            self.pre.append("function opt(x: i32): Option<i32> { return Option.Some(x); }")
            v = self.fresh("gv")
            return [f"match (opt(total)) {{ Option.Some({v}) => {{ total = total + {v};", inner, "}, Option.None => { total = 2i32; } };"]
        if kind == "while":
            k = self.fresh("k")
            return [f"let mut {k} = 0i32;", f"while ({k} < 2i32) {{", inner, f"{k} = {k} + 1i32;", "}"]
        if kind == "fieldif":
            m = max(1, self.path_m)
            p = self.param("r", self.rtype(m))
            return [f"if ({p}{'.v' * (m - 1)}.on) {{", inner, "}"]
        raise AssertionError(kind)

    def block(self, depth):
        r = self.r
        out, post = [], []
        if depth == 0 and self.value_at == "top":
            out, post = self.values(self.nvalues)
        elif self.value_at == "spread":
            out, post = self.values(self.nvalues // (self.depth_goal + 1))
        elif self.value_at == "inner" and depth == self.depth_goal:
            out, post = self.values(self.nvalues)
        items = []
        if depth < self.depth_goal:
            inner = self.block(depth + 1)
            pieces = [("nest", self.nest(inner))]
            extra = sum(1 for _ in range(2) if r.random() < self.nslots / (3.0 * (self.depth_goal + 1)))
            for _ in range(extra):
                pieces.append(("slot", self.slot()))
            r.shuffle(pieces)
            items = pieces
        else:
            items = [("slot", self.slot()) for _ in range(max(1, self.nslots if self.depth_goal == 0 else 1))]
        for tag, piece in items:
            out.append(piece if tag == "nest" else piece)
        return out + post

    def flat(self, kind, i):
        r = random.Random(i * 7919 + 13)
        if kind == "same" and self.flat_bools:
            return f"if ({r.choice(self.flat_bools)}) {{ total = total + 1i32; }}"
        if kind == "cmp":
            if not self.cmp_param:
                self.cmp_param = f"value{i}"
                self.flat_params.append((self.cmp_param, "i32"))
            return f"if ({self.cmp_param} > {i}i32) {{ total = total + 1i32; }}"
        if kind == "field":
            if not self.field_param:
                self.field_param = f"w{i}"
                self.flat_params.append((self.field_param, "W"))
            self.nfields += 1
            return f"if ({self.field_param}.f{self.nfields - 1}) {{ total = total + 1i32; }}"
        if kind == "tmp":
            self.need_get = True
            b = f"b{i}"
            self.flat_params.append((b, "bool"))
            self.flat_bools.append(b)
            return f"match (get(total)) {{ Result.Ok(g{i}) => {{ if ({b}) {{ total = total + g{i}; }} }}, Result.Err(_) => {{ total = 2i32; }} }};"
        b = f"b{i}"
        self.flat_params.append((b, "bool"))
        self.flat_bools.append(b)
        if kind == "ifelse":
            return f"if ({b}) {{ total = total + 1i32; }} else {{ total = total + 2i32; }}"
        if kind == "bm":
            return f"match ({b}) {{ true => {{ total = total + 1i32; }}, false => {{ total = 2i32; }} }};"
        if kind == "ifret":
            return f"if ({b}) {{ return total; }}"
        if kind == "bmval":
            return f"let n{i} = match ({b}) {{ true => 1i32, false => 2i32 }}; total = total + n{i};"
        if kind == "ifnot":
            return f"if (!{b}) {{ total = total + 1i32; }}"
        if kind == "elseif":
            c = f"d{i}"
            self.flat_params.append((c, "bool"))
            return f"if ({b}) {{ total = total + 1i32; }} else if ({c}) {{ total = total + 2i32; }} else {{ total = total + 3i32; }}"
        return f"if ({b}) {{ total = total + 1i32; }}"

    def render(self, n):
        self.flat_params, self.flat_bools, self.cmp_param, self.field_param, self.nfields, self.need_get = [], [], None, None, 0, False
        for s in self.slots:
            s["items"] = []
        order = list(range(len(self.slots)))
        random.Random(len(self.slots) * 31 + self.counter).shuffle(order)
        for i in range(n):
            s = self.slots[order[i % len(order)]]
            s["items"].append(self.flat(s["kind"], i))
        lines = []

        def walk(node):
            for item in node:
                if isinstance(item, dict):
                    lines.extend(item["items"])
                elif isinstance(item, list):
                    walk(item)
                else:
                    lines.append(item)
        walk(self.body)
        params = list(self.params)
        if self.order == "desc":
            params.reverse()
        elif self.order == "shuf":
            random.Random(self.counter).shuffle(params)
        flat_params = list(self.flat_params)
        if self.order == "desc":
            params = flat_params[::-1] + params
        elif self.order == "shuf":
            params = params + flat_params
            random.Random(self.counter + n * 0).shuffle(params)
        else:
            params = params + flat_params
        types = list(self.types)
        if self.field_param:
            types.append("type W = { " + "; ".join(f"f{j}: bool" for j in range(max(1, self.nfields))) + " };")
        imports = set(self.imports)
        pre = list(dict.fromkeys(self.pre))
        if self.need_get and "function get(x: i32): Result<i32> { return Result.Ok(x); }" not in pre:
            imports.add("import std::{Result, Err};")
            pre.append("function get(x: i32): Result<i32> { return Result.Ok(x); }")
        head = sorted(imports)
        if self.called:
            head = ["import std::log;"] + head
        text = "\n".join(head + types + pre) + "\n"
        text += "function probe(" + ", ".join(f"{a}: {b}" for a, b in params) + "): i32 {\n    let mut total: i32 = 0i32;\n"
        text += "\n".join("    " + line for line in lines if line)
        text += "\n    return total;\n}\n"
        if self.called and all(t in ("bool", "i32") for _, t in params):
            args = ", ".join("true" if t == "bool" else "1i32" for _, t in params)
            text += f"let r = probe({args});\nif (r == 8i32) {{ log(\"eight\"); }}\n"
        return text

    def describe(self):
        return (f"order={self.order} depth={self.depth_goal} values={self.nvalues}@{self.value_at} slots={len(self.slots)} "
                f"nests={','.join(self.nest_kinds)} flats={','.join(self.flat_kinds)} vals={','.join(self.value_kinds)} "
                f"text={self.text_l} path={self.path_m} called={self.called}")


# --------------------------------------------------------------------------- budget (ci-2jku5 probe-budget gen.S)

def _fn(ps, body, pre="", ret="i32", init="let mut total: i32 = 0i32;", end="return total;", call=None):
    return f"{pre}function probe({ps}): {ret} {{\n    {init}\n{body}    {end}\n}}\n" + (call or "")


def _nest(d, inner):
    return "".join(f"    if (q{i}) {{\n" for i in range(d)) + inner + "    }\n" * d


def _qp(d):
    return "".join(f"q{i}: bool, " for i in range(d))


_BP = lambda n: ", ".join(f"b{i}: bool" for i in range(n))
_IP = lambda n: ", ".join(f"x{i}: i32" for i in range(n))
_J = lambda n, f: "".join("    " + f(i) + "\n" for i in range(n))
_IF = lambda i: f"if (b{i}) {{ total = total + 1i32; }}"
_BM = lambda i: f"match (b{i}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};"
_IM = lambda i: f"match (x{i}) {{ 0 => {{ total = 1i32; }}, _ => {{ total = 2i32; }} }};"

BUDGET = {}
for _d in (3, 4, 6, 8, 10):
    BUDGET[f"nest{_d:02}_ifs"] = lambda n, d=_d: _fn(_qp(d) + _BP(n), _nest(d, _J(n, _IF)))
for _m in (10, 30, 60):
    BUDGET[f"locals{_m}_ifs"] = lambda n, m=_m: _fn(_BP(n), _J(m, lambda i: f"let v{i} = {i}i32;") + _J(n, _IF) + _J(m, lambda i: f"total = total + v{i};"))
    BUDGET[f"locals{_m}_boolm"] = lambda n, m=_m: _fn(_BP(n), _J(m, lambda i: f"let v{i} = {i}i32;") + _J(n, _BM) + _J(m, lambda i: f"total = total + v{i};"))
    BUDGET[f"locals{_m}_nest4_ifs"] = lambda n, m=_m: _fn(_qp(4) + _BP(n), _J(m, lambda i: f"let v{i} = {i}i32;") + _nest(4, _J(n, _IF)))
BUDGET["boollocals20_ifs"] = lambda n: _fn("w: bool, " + _BP(n), _J(20, lambda i: f"let v{i} = w;") + _J(n, _IF) + _J(20, lambda i: f"if (v{i}) {{ total = 2i32; }}"))
for _d in (4, 8):
    BUDGET[f"matchnest{_d}_ifs"] = lambda n, d=_d: _fn(_qp(d) + _BP(n), "".join(f"    match (q{i}) {{ true => {{\n" for i in range(d)) + _J(n, _IF) + "    }, false => { total = 3i32; } };\n" * d)
for _nm, _A in (("boolm", _BM), ("i32m", _IM)):
    _P = _BP if _nm == "boolm" else _IP
    BUDGET[f"while_{_nm}"] = lambda n, A=_A, P=_P: _fn(P(n), "    let mut k = 0i32;\n    while (k < 3i32) {\n" + _J(n, A) + "    k = k + 1i32;\n    }\n")
BUDGET["elseif_bools"] = lambda n: _fn(_BP(n), "    " + " else ".join(f"if (b{i}) {{ total = {i}i32; }}" for i in range(n)) + " else { total = 99i32; }\n")
BUDGET["elseif_cmp"] = lambda n: _fn("v: i32", "    " + " else ".join(f"if (v == {i}i32) {{ total = {i}i32; }}" for i in range(n)) + " else { total = 99i32; }\n")
BUDGET["literals_stmt"] = lambda n: _fn("v: i32", "    match (v) { " + " ".join(f"{i} => {{ total = {i}i32; }}," for i in range(n)) + " _ => { total = 9i32; } };\n")
BUDGET["literals_guarded"] = lambda n: _fn("v: i32, g: bool", "    match (v) { " + " ".join(f"{i} if (g) => {{ total = {i}i32; }}," for i in range(n)) + " _ => { total = 9i32; } };\n")
BUDGET["literals8_seq"] = lambda n: _fn(_IP(n), _J(n, lambda i: f"match (x{i}) {{ " + " ".join(f"{k} => {{ total = {k}i32; }}," for k in range(8)) + " _ => { total = 9i32; } };"))


def _chain(k, body, ps, args):
    return lambda n: "".join(
        f"function f{j}({ps(k)}): i32 {{\n    let mut total: i32 = 0i32;\n{_J(k, body)}"
        + (f"    total = total + f{j-1}({args(k)});\n" if j else "")
        + "    return total;\n}\n" for j in range(n))


_AB = lambda k: ", ".join(f"b{i}" for i in range(k))
_AI = lambda k: ", ".join(f"x{i}" for i in range(k))
BUDGET["calls_boolm20"] = _chain(20, _BM, _BP, _AB)
BUDGET["calls_ifs7"] = _chain(7, _IF, _BP, _AB)
BUDGET["calls_i32m9"] = _chain(9, _IM, _IP, _AI)
BUDGET["called_boolm"] = lambda n: _fn(_BP(n), _J(n, _BM), call=f"let r = probe({', '.join(['true']*n)});\n")
BUDGET["called_ifs"] = lambda n: _fn(_BP(n), _J(n, _IF), call=f"let r = probe({', '.join(['true']*n)});\n")


# --------------------------------------------------------------------------- fams1/2/4 (ci-vubhy search/fam*.py)

def fams1(k, m, D, reassign, n):
    """ci-vubhy fam1 'reassign': k located values, a reference local reassigned after each inner block."""
    T = "".join(f"type R{i} = {{ v: {'i32' if i == 0 else f'R{i-1}'}; on: bool }};\n" for i in range(m))
    ps = ["z: bool", "y: bool"] + ([f"r: R{m-1}"] if m else []) + [f"q{i}: bool" for i in range(D)] + [f"b{i}: bool" for i in range(n)]
    L = ["let mut total: i32 = 0i32;", "let mut c0 = &z;"]
    for j in range(k):
        L.append(f"let a{j} = &r{'.v'*m};" if m else f"let a{j} = &z;")
    for i in range(D):
        L.append(f"if (q{i}) {{")
    for i in range(n):
        L.append(f"if (b{i}) {{ total = total + 1i32; }}")
    for i in range(D):
        if reassign:
            L.append(f"c0 = &{'y' if i % 2 == 0 else 'z'};")
        L.append("}")
    L.append("if (*c0) { total = total + 1i32; }")
    if m:
        L.append("total = total + *a0;")
    return T + "function probe(" + ", ".join(ps) + "): i32 {\n" + "\n".join(L) + "\nreturn total;\n}\n"


def fams2(k, D, n, kind, flat="if"):
    """ci-vubhy fam2 'nest kinds': k references, D nests of one kind, n flat statements innermost."""
    pre, imp = [], []
    ps = ["z: bool"]
    L = ["let mut total: i32 = 0i32;"]
    for j in range(k):
        L.append(f"let a{j} = &z;")
    close = []
    for i in range(D):
        if kind == "if":
            ps.append(f"q{i}: bool"); L.append(f"if (q{i}) {{"); close.append("}")
        elif kind == "ifelse":
            ps.append(f"q{i}: bool"); L.append(f"if (q{i}) {{"); close.append("} else { total = total + 2i32; }")
        elif kind == "boolm":
            ps.append(f"q{i}: bool"); L.append(f"match (q{i}) {{ true => {{"); close.append("}, false => { total = 2i32; } };")
        elif kind == "i32m":
            ps.append(f"x{i}: i32"); L.append(f"match (x{i}) {{ {i}i32 => {{"); close.append("}, _ => { total = 1i32; } };")
        elif kind == "text":
            ps.append(f"s{i}: &string"); L.append(f'match (s{i}) {{ "t{i}" => {{'); close.append("}, _ => { total = 1i32; } };")
        elif kind == "opt":
            imp.append("import std::option::Option;"); ps.append(f"o{i}: Option<i32>"); L.append(f"match (o{i}) {{ Option.Some(v{i}) => {{ total = total + v{i};"); close.append("}, Option.None => { total = 2i32; } };")
        elif kind == "tmpres":
            imp.append("import std::{Result, Err};"); pre.append("function get(x: i32): Result<i32> { return Result.Ok(x); }"); L.append(f"match (get(total)) {{ Result.Ok(v{i}) => {{ total = total + v{i};"); close.append("}, Result.Err(_) => { total = 2i32; } };")
        elif kind == "cmp":
            ps.append(f"x{i}: i32"); L.append(f"if (x{i} > {i}i32) {{"); close.append("}")
        else:
            raise Failure(f"fams2 kind {kind}")
    for i in range(n):
        ps.append(f"b{i}: bool")
        L.append({"if": f"if (b{i}) {{ total = total + 1i32; }}",
                  "bm": f"match (b{i}) {{ true => {{ total = total + 1i32; }}, false => {{ total = 2i32; }} }};"}[flat])
    L += close[::-1]
    return "\n".join(dict.fromkeys(imp)) + "\n" + "\n".join(dict.fromkeys(pre)) + "\nfunction probe(" + ", ".join(ps) + "): i32 {\n" + "\n".join(L) + "\nreturn total;\n}\n"


def fams4(k, D, n, kinds):
    """ci-vubhy fam4 'called': a runnable program with D scalar-match nests and n flat ifs."""
    kind_list = list(kinds)
    ps = ["z: bool"]; args = ["true"]
    L = ["let mut total: i32 = 0i32;"]
    for j in range(k):
        L.append(f"let a{j} = &z;")
    close = []
    for i in range(D):
        kd = kind_list[i % len(kind_list)]
        if kd == "if":
            ps.append(f"q{i}: bool"); args.append("true"); L.append(f"if (q{i}) {{"); close.append("}")
        elif kd == "boolm":
            ps.append(f"q{i}: bool"); args.append("true"); L.append(f"match (q{i}) {{ true => {{"); close.append("}, false => { total = 2i32; } };")
        elif kd == "i32m":
            ps.append(f"x{i}: i32"); args.append(f"{i}i32"); L.append(f"match (x{i}) {{ {i}i32 => {{"); close.append("}, _ => { total = 1i32; } };")
        elif kd == "callb":
            L.append("match (idb(true)) { true => {"); close.append("}, false => { total = 2i32; } };")
        elif kd == "callm":
            L.append(f"match (id({i}i32)) {{ {i}i32 => {{"); close.append("}, _ => { total = 1i32; } };")
        elif kd == "exprm":
            ps.append(f"x{i}: i32"); args.append(f"{i}i32"); L.append(f"match (x{i} + 1i32) {{ {i+1}i32 => {{"); close.append("}, _ => { total = 1i32; } };")
        elif kd == "totalm":
            L.append("match (total) { 0i32 => {"); close.append("}, _ => { total = 1i32; } };")
        elif kd == "cmpm":
            ps.append(f"x{i}: i32"); args.append(f"{i+5}i32"); L.append(f"match (x{i} > 1i32) {{ true => {{"); close.append("}, false => { total = 2i32; } };")
        elif kd == "i32mw":
            ps.append(f"x{i}: i32"); args.append(f"{i}i32"); L.append(f"match (x{i}) {{ _ => {{"); close.append("} };")
        else:
            raise Failure(f"fams4 kind {kd}")
    for i in range(n):
        ps.append(f"b{i}: bool"); args.append("true")
        L.append(f"if (b{i}) {{ total = total + 1i32; }}")
    L += close[::-1]
    return ("import std::log;\nfunction id(x: i32): i32 { return x; }\nfunction idb(x: bool): bool { return x; }\nfunction probe(" + ", ".join(ps) + "): i32 {\n" + "\n".join(L)
            + "\nreturn total;\n}\nlet r = probe(" + ", ".join(args) + f");\nif (r == {n}i32) {{ log(\"all\"); }}\n")


# --------------------------------------------------------------------------- deadarm (ci-vjyzc fuzz.py) and iu3rx

_DEADARM_PRE = 'import std::log;\nfunction take(s: string): void { log(s); }\n'
_DEADARM_CALLS = [(b, x) for b in (True, False) for x in (0, 1, 2)]


def deadarm(seed):
    """ci-vjyzc's fuzz: a bool match with a wildcard arm; one arm moves s, s used after."""
    r = random.Random(seed)
    n = r.randint(2, 6)
    arms = []
    for _ in range(n):
        k = r.random()
        pat = "true" if k < 0.35 else "false" if k < 0.7 else "_"
        g = r.choice([None, None, 0, 1])
        arms.append((pat, g))
    if not any(p == "_" for p, _ in arms):
        arms[r.randrange(n)] = ("_", r.choice([None, 0]))
    j = r.randrange(n)
    a = ", ".join(f'{p}{"" if g is None else f" if (x == {g})"} => {{ log("{i}"); {"take(s); " if i == j else ""}}}' for i, (p, g) in enumerate(arms))
    return (_DEADARM_PRE + f'function f(b: bool, x: i32): void {{ let s = "a"; match (b) {{ {a} }}; take(s); }}\n'
            + " ".join(f"f({str(b).lower()}, {x});" for b, x in _DEADARM_CALLS) + "\n")


def iu3rx(family, n):
    """ci-iu3rx's budget directed families, the self-contained ones."""
    if family == "ticket":
        ps = ", ".join(f"b{i}: bool" for i in range(n))
        ms = "\n".join(f"match (b{i}) {{ true => {{ invalidate(&mut current); output = match (current) {{ _ => current }}; }}, false => {{ invalidate(&mut current); output = match (current) {{ _ => current }}; }} }};" for i in range(n))
        return f"function invalidate(flag: &mut bool): void {{}}\nfunction probe(flag: bool, {ps}): bool {{\nlet mut current = flag; let mut output = false;\n{ms}\nreturn output;\n}}\n"
    if family == "flat2":
        return ("function probe(" + ", ".join(f"c{i}: i32" for i in range(n)) + "): i32 {\n    let mut total: i32 = 0i32;\n"
                + "".join(f"    match (c{i}) {{ 0 => {{ total = 0i32; }}, 1 => {{ total = 1i32; }}, _ => {{ total = 9; }} }};\n" for i in range(n))
                + "    return total;\n}\n")
    if family == "ifscompare":
        return ("function score(value: i32): i32 {\n    let mut total: i32 = 0i32;\n"
                + "".join(f"    if (value > {i}i32) {{ total = total + {i+1}i32; }}\n" for i in range(n))
                + "    return total;\n}\n")
    if family == "guardedlit":
        return ("function probe(g: bool, " + ", ".join(f"x{i}: i32" for i in range(n)) + "): i32 {\n    let mut total: i32 = 0i32;\n"
                + "".join(f"    match (x{i}) {{ 0 if (g) => {{ total = 1i32; }}, _ => {{ total = 2i32; }} }};\n" for i in range(n))
                + "    return total;\n}\n")
    raise Failure(f"iu3rx family {family}")


# --------------------------------------------------------------------------- the seeds file

FAMILIES = ("budget", "genome", "fams1", "fams2", "fams4", "deadarm", "iu3rx")


def render(family, params):
    """The source of one generated program, or a Failure naming the row."""
    if family == "budget":
        name, n = params[0], int(params[1])
        if name not in BUDGET:
            raise Failure(f"budget family {name} does not exist")
        return BUDGET[name](n)
    if family == "genome":
        return Prog(int(params[0])).render(int(params[1]))
    if family == "fams1":
        k, m, D, reassign, n = (int(params[0]), int(params[1]), int(params[2]), bool(int(params[3])), int(params[4]))
        return fams1(k, m, D, reassign, n)
    if family == "fams2":
        return fams2(int(params[0]), int(params[1]), int(params[2]), params[3], params[4] if len(params) > 4 else "if")
    if family == "fams4":
        return fams4(int(params[0]), int(params[1]), int(params[2]), params[3].split("+"))
    if family == "deadarm":
        return deadarm(int(params[0]))
    if family == "iu3rx":
        return iu3rx(params[0], int(params[1]))
    raise Failure(f"unknown family {family}")


def programs(seeds, workdir):
    """Write every row of the seeds file under workdir and return one staging spec per program."""
    workdir = Path(workdir)
    if workdir.exists():
        shutil.rmtree(workdir)
    workdir.mkdir(parents=True)
    specs = []
    for number, line in enumerate(Path(seeds).read_text().splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split("\t")
        family, params = fields[0], fields[1:]
        if family not in FAMILIES or not params:
            raise Failure(f"{seeds}:{number}: {line!r} is not a family row")
        try:
            text = render(family, params)
        except Failure:
            raise
        except (ValueError, IndexError) as error:
            raise Failure(f"{seeds}:{number}: bad parameters for {family}: {error}") from error
        name = f"{family}/{'-'.join(params)}.rill"
        destination = workdir / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(text)
        specs.append((name, "file", destination.as_posix(), ""))
    return specs