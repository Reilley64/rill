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


# ---------------------------------------------------------------------------
# budget: ci-2jku5's probe-budget generator, verbatim (all six rounds). The
# fourteen shapes the first review lost at the work limit are rows of this family.

"""Shapes for probe 4. gen.S maps name -> f(n) -> source."""
bp=lambda n:", ".join(f"b{i}: bool" for i in range(n)); ip=lambda n:", ".join(f"x{i}: i32" for i in range(n))
J=lambda n,f:"".join("    "+f(i)+"\n" for i in range(n))
def fn(ps,body,pre="",ret="i32",init="let mut total: i32 = 0i32;",end="return total;",call=None):
    return f"{pre}function probe({ps}): {ret} {{\n    {init}\n{body}    {end}\n}}\n"+(call or "")
def nest(d,inner,ps=""): return "".join(f"    if (q{i}) {{\n" for i in range(d))+inner+"    }\n"*d
qp=lambda d:"".join(f"q{i}: bool, " for i in range(d))
IF=lambda i:f"if (b{i}) {{ total = total + 1i32; }}"
BM=lambda i:f"match (b{i}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};"
IM=lambda i:f"match (x{i}) {{ 0 => {{ total = 1i32; }}, _ => {{ total = 2i32; }} }};"
S={}
# deep nesting around named-bool ifs: each level re-keys all states
for d in (3,4,6,8,10): S[f"nest{d:02}_ifs"]=lambda n,d=d: fn(qp(d)+bp(n),nest(d,J(n,IF)))
# many live locals, so the state is large
for m in (10,30,60):
    S[f"locals{m}_ifs"]=lambda n,m=m: fn(bp(n),J(m,lambda i:f"let v{i} = {i}i32;")+J(n,IF)+J(m,lambda i:f"total = total + v{i};"))
    S[f"locals{m}_boolm"]=lambda n,m=m: fn(bp(n),J(m,lambda i:f"let v{i} = {i}i32;")+J(n,BM)+J(m,lambda i:f"total = total + v{i};"))
    S[f"locals{m}_nest4_ifs"]=lambda n,m=m: fn(qp(4)+bp(n),J(m,lambda i:f"let v{i} = {i}i32;")+nest(4,J(n,IF)))
S["boollocals20_ifs"]=lambda n: fn("w: bool, "+bp(n),J(20,lambda i:f"let v{i} = w;")+J(n,IF)+J(20,lambda i:f"if (v{i}) {{ total = 2i32; }}")) 
for d in (4,8): S[f"matchnest{d}_ifs"]=lambda n,d=d: fn(qp(d)+bp(n),"".join(f"    match (q{i}) {{ true => {{\n" for i in range(d))+J(n,IF)+"    }, false => { total = 3i32; } };\n"*d)
# loops
for nm,A in(("boolm",BM),("i32m",IM)):
    P=bp if nm=="boolm" else ip
    S[f"while_{nm}"]=lambda n,A=A,P=P: fn(P(n),"    let mut k = 0i32;\n    while (k < 3i32) {\n"+J(n,A)+"    k = k + 1i32;\n    }\n")
    S[f"while2_{nm}"]=lambda n,A=A,P=P: fn(P(n),"    let mut k = 0i32;\n    while (k < 3i32) {\n    let mut j = 0i32;\n    while (j < 3i32) {\n"+J(n,A)+"    j = j + 1i32;\n    }\n    k = k + 1i32;\n    }\n")
    S[f"loopafter_{nm}"]=lambda n,A=A,P=P: fn(P(n),J(n,A)+"    let mut k = 0i32;\n    while (k < 3i32) { k = k + 1i32; }\n")
S["loop_each"]=lambda n: fn(bp(n),"    let mut k = 0i32;\n"+J(n,lambda i:f"while (k < {i+1}i32) {{ match (b{i}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }}; k = k + 1i32; }}"))
S["loop_break_continue"]=lambda n: fn(bp(n),"    let mut k = 0i32;\n    while (k < 3i32) {\n    k = k + 1i32;\n"+J(n,lambda i:f"if (b{i}) {{ total = {i}i32; {'continue' if i%2 else 'break'}; }}")+"    }\n")
S["for_list_boolm"]=lambda n: fn("xs: List<i32>, "+bp(n),"    for (let y of xs) {\n"+J(n,BM)+"    }\n",pre="import std::List;\n")
S["for_list_ifs"]=lambda n: fn("xs: List<i32>, "+bp(n),"    for (let y of xs) {\n"+J(n,IF)+"    }\n",pre="import std::List;\n")
# strings / lists in the arms
S["arm_move_string"]=lambda n: fn(bp(n),J(n,lambda i:f'let s{i} = "a"; match (b{i}) {{ true => {{ dispose(s{i}); }}, false => {{ let t = s{i}; }} }};'))
S["arm_move_one_side"]=lambda n: fn(bp(n),J(n,lambda i:f'let s{i} = "a"; match (b{i}) {{ true => {{ dispose(s{i}); }}, false => {{ total = 1i32; }} }};'))
S["arm_borrow_log"]=lambda n: fn(bp(n),'    let s = "a";\n'+J(n,lambda i:f'match (b{i}) {{ true => {{ log(&s); }}, false => {{ log("n"); }} }};'),pre="import std::log;\n")
S["arm_append"]=lambda n: fn(bp(n),'    let mut s = "a";\n'+J(n,lambda i:f'match (b{i}) {{ true => {{ append(&mut s, &"x"); }}, false => {{ total = 1i32; }} }};'),pre="import std::string::append;\n")
S["i32_arm_append"]=lambda n: fn(ip(n),'    let mut s = "a";\n'+J(n,lambda i:f'match (x{i}) {{ 0 => {{ append(&mut s, &"x"); }}, 1 => {{ append(&mut s, &"y"); }}, _ => {{ total = 1i32; }} }};'),pre="import std::string::append;\n")
S["value_string"]=lambda n: fn(bp(n),J(n,lambda i:f'let s{i} = match (b{i}) {{ true => "a", false => "b" }};'))
S["value_ref"]=lambda n: fn(bp(n),'    let s = "a"; let t = "b";\n'+J(n,lambda i:f'let r{i} = match (b{i}) {{ true => &s, false => &t }};'))
S["arm_list"]=lambda n: fn(bp(n),J(n,lambda i:f'let l{i}: List<i32> = [1, 2]; match (b{i}) {{ true => {{ dispose(l{i}); }}, false => {{ total = 1i32; }} }};'),pre="import std::List;\n")
# chains
S["elseif_bools"]=lambda n: fn(bp(n),"    "+" else ".join(f"if (b{i}) {{ total = {i}i32; }}" for i in range(n))+" else { total = 99i32; }\n")
S["elseif_cmp"]=lambda n: fn("v: i32","    "+" else ".join(f"if (v == {i}i32) {{ total = {i}i32; }}" for i in range(n))+" else { total = 99i32; }\n")
S["elseif_then_ifs"]=lambda n: fn("v: i32, "+bp(n),"    "+" else ".join(f"if (v == {i}i32) {{ total = {i}i32; }}" for i in range(8))+" else { total = 99i32; }\n"+J(n,IF))
S["elseif4_seq"]=lambda n: fn(ip(n),J(n,lambda i:" else ".join(f"if (x{i} == {k}i32) {{ total = {k}i32; }}" for k in range(4))+" else { total = 9i32; }"))
S["ladder_nested_else"]=lambda n: fn(bp(n),"".join(f"    if (b{i}) {{ total = {i}i32; }} else {{\n" for i in range(n))+"    }\n"*n)
# literals
S["literals_stmt"]=lambda n: fn("v: i32","    match (v) { "+" ".join(f"{i} => {{ total = {i}i32; }}," for i in range(n))+" _ => { total = 9i32; } };\n")
S["literals_value"]=lambda n: f"function probe(v: i32): i32 {{ return match (v) {{ {' '.join(f'{i} => {i+1}i32,' for i in range(n))} _ => 0i32 }}; }}\n"
S["literals_guarded"]=lambda n: fn("v: i32, g: bool","    match (v) { "+" ".join(f"{i} if (g) => {{ total = {i}i32; }}," for i in range(n))+" _ => { total = 9i32; } };\n")
S["literals_guard_cmp"]=lambda n: fn("v: i32, w: i32","    match (v) { "+" ".join(f"{i} if (w == {i}i32) => {{ total = {i}i32; }}," for i in range(n))+" _ => { total = 9i32; } };\n")
S["literals8_seq"]=lambda n: fn(ip(n),J(n,lambda i:f"match (x{i}) {{ "+" ".join(f"{k} => {{ total = {k}i32; }}," for k in range(8))+" _ => { total = 9i32; } };"))
S["literals_ifs_in_arm"]=lambda n: fn("v: i32, "+bp(6),"    match (v) { "+" ".join(f"{i} => {{ "+" ".join(IF(k) for k in range(4))+" }," for i in range(n))+" _ => { total = 9i32; } };\n")
S["literals_return"]=lambda n: fn("v: i32","    match (v) { "+" ".join(f"{i} => {{ return {i}i32; }}," for i in range(n))+" _ => { total = 9i32; } };\n")
# functions calling each other
def chain(k,body,ps,args): return lambda n: "".join(f"function f{j}({ps(k)}): i32 {{\n    let mut total: i32 = 0i32;\n{J(k,body)}"+(f"    total = total + f{j-1}({args(k)});\n" if j else "")+"    return total;\n}\n" for j in range(n))
ab=lambda k:", ".join(f"b{i}" for i in range(k)); ai=lambda k:", ".join(f"x{i}" for i in range(k))
S["calls_boolm20"]=chain(20,BM,bp,ab); S["calls_ifs7"]=chain(7,IF,bp,ab); S["calls_i32m9"]=chain(9,IM,ip,ai)
S["calls_mixed_called"]=lambda n: chain(5,BM,bp,ab)(n)+f"let r = f{n-1}(true, false, true, false, true);\n"
S["called_boolm"]=lambda n: fn(bp(n),J(n,BM),call=f"let r = probe({', '.join(['true']*n)});\n")
S["called_i32m"]=lambda n: fn(ip(n),J(n,IM),call=f"let r = probe({', '.join(['1']*n)});\n")
S["called_ifs"]=lambda n: fn(bp(n),J(n,IF),call=f"let r = probe({', '.join(['true']*n)});\n")
S["toplevel_boolm"]=lambda n: "import std::log;\nlet b = true;\n"+"".join('match (b) { true => { log("t"); }, false => { log("f"); } };\n' for i in range(n))
S["toplevel_i32m"]=lambda n: "import std::log;\nlet x = 3i32;\n"+"".join(f'match (x) {{ {i} => {{ log("t"); }}, _ => {{ log("f"); }} }};\n' for i in range(n))
S["toplevel_ifs"]=lambda n: "import std::log;\n"+"".join(f"let b{i} = true;\n" for i in range(n))+"".join(f'if (b{i}) {{ log("t"); }}\n' for i in range(n))
# closures
S["closure_boolm"]=lambda n: fn("z: i32","    let work = ("+bp(n)+"): i32 => {\n    let mut total: i32 = 0i32;\n"+J(n,BM)+"    return total;\n    };\n")
S["closure_capture_m"]=lambda n: fn(bp(n),"    let work = () => {\n    let mut t: i32 = 0i32;\n"+J(n,lambda i:f"match (b{i}) {{ true => {{ t = 1i32; }}, false => {{ t = 2i32; }} }};")+"    return t;\n    };\n")
S["closure_many"]=lambda n: fn("b: bool",J(n,lambda i:f"let w{i} = () => match (b) {{ true => 1i32, false => 2i32 }};"))
# mixed
S["mixed_return"]=lambda n: fn(bp(n)+", "+ip(n),J(n,lambda i:[f"if (b{i}) {{ return {i}i32; }}",f"match (b{i}) {{ true => {{ total = 1i32; }}, false => {{ return 2i32; }} }};",f"match (x{i}) {{ 0 => {{ return 1i32; }}, _ => {{ total = 2i32; }} }};"][i%3]))
S["mixed_seq"]=lambda n: fn(bp(n)+", "+ip(n),J(n,lambda i:[IF,BM,IM][i%3](i)))
S["match_with_if_arms"]=lambda n: fn("c: bool, "+bp(n),J(n,lambda i:f"match (b{i}) {{ true => {{ if (c) {{ total = 1i32; }} }}, false => {{ if (c) {{ total = 2i32; }} else {{ total = 3i32; }} }} }};"))
S["return_only"]=lambda n: fn(bp(n),J(n,lambda i:f"match (b{i}) {{ true => {{ return {i}i32; }}, false => {{ total = 2i32; }} }};"))
S["and_or"]=lambda n: fn(bp(n),J(n-1,lambda i:f"if (b{i} && b{i+1}) {{ total = total + 1i32; }}"))
S["and_or_match"]=lambda n: fn(bp(n),J(n-1,lambda i:f"match (b{i} || b{i+1}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};"))
S["match_not"]=lambda n: fn(bp(n),J(n,lambda i:f"match (!b{i}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};"))
S["bool_let_then_ifs"]=lambda n: fn(bp(n),J(n,lambda i:f"let c{i} = match (b{i}) {{ true => false, false => true }};")+J(n,lambda i:f"if (c{i}) {{ total = 1i32; }}"))
S["set_flags"]=lambda n: fn(bp(n),J(n,lambda i:f"let mut c{i} = false; if (b{i}) {{ c{i} = true; }}")+J(n,lambda i:f"if (c{i}) {{ total = 1i32; }}"))
S["same_bool_ifs"]=lambda n: fn("b0: bool",J(n,lambda i:"if (b0) { total = total + 1i32; }"))
S["same_bool_m"]=lambda n: fn("b0: bool",J(n,lambda i:BM(0)))
# Result / Option
R="import std::{Result, Err};\nfunction get(x: i32): Result<i32> { return Result.Ok(x); }\n"
S["q_calls"]=lambda n: fn("x: i32",J(n,lambda i:"total = get(x)?;"),pre=R,ret="Result<i32>",end="return Result.Ok(total);")
S["q_in_arms"]=lambda n: fn("x: i32, "+bp(n),J(n,lambda i:f"match (b{i}) {{ true => {{ total = get(x)?; }}, false => {{ total = 2i32; }} }};"),pre=R,ret="Result<i32>",end="return Result.Ok(total);")
S["result_match"]=lambda n: fn("x: i32",J(n,lambda i:"match (get(x)) { Result.Ok(v) => { total = v; }, Result.Err(_) => { total = 2i32; } };"),pre=R)
S["result_match_boolm"]=lambda n: fn("x: i32, "+bp(n),J(n,lambda i:f"match (get(x)) {{ Result.Ok(v) => {{ {BM(i)} }}, Result.Err(_) => {{ total = 2i32; }} }};"),pre=R)
O="import std::option::Option;\n"
op=lambda n:", ".join(f"o{i}: Option<i32>" for i in range(n))
S["option_match"]=lambda n: fn(op(n),J(n,lambda i:f"match (o{i}) {{ Option.Some(v) => {{ total = v; }}, Option.None => {{ total = 2i32; }} }};"),pre=O)
S["option_match_ifs"]=lambda n: fn("c: bool, "+op(n),J(n,lambda i:f"match (o{i}) {{ Option.Some(v) => {{ if (c) {{ total = v; }} }}, Option.None => {{ total = 2i32; }} }};"),pre=O)
S["option_q"]=lambda n: fn(op(n)+", "+bp(n),J(n,lambda i:f"match (b{i}) {{ true => {{ total = o{i}?; }}, false => {{ total = 2i32; }} }};"),pre=O,ret="Option<i32>",end="return Option.Some(total);")
S["guard_let"]=lambda n: fn(op(n),J(n,lambda i:f"guard let v{i} = o{i} else {{ return {i}i32; }}"),pre=O)
E="enum Shape { A(i32), B(i32), C }\n"; sp=lambda n:", ".join(f"s{i}: Shape" for i in range(n))
S["enum_match"]=lambda n: fn(sp(n),J(n,lambda i:f"match (s{i}) {{ Shape.A(v) => {{ total = v; }}, Shape.B(v) => {{ total = v; }}, Shape.C => {{ total = 0i32; }} }};"),pre=E)
S["enum_match_boolm"]=lambda n: fn(sp(n)+", "+bp(n),J(n,lambda i:f"match (s{i}) {{ Shape.A(v) => {{ {BM(i)} }}, _ => {{ total = 0i32; }} }};"),pre=E)
# fields, calls
T="type Rec = { on: bool; n: i32; name: string };\nfunction isOn(r: &Rec): bool { return r.on; }\nfunction num(r: &Rec): i32 { return r.n; }\n"
S["field_bool"]=lambda n: fn("r: &Rec",J(n,lambda i:"match (r.on) { true => { total = 1i32; }, false => { total = 2i32; } };"),pre=T)
S["field_i32"]=lambda n: fn("r: &Rec",J(n,lambda i:f"match (r.n) {{ {i} => {{ total = 1i32; }}, _ => {{ total = 2i32; }} }};"),pre=T)
S["field_if"]=lambda n: fn("r: &Rec",J(n,lambda i:"if (r.on) { total = total + 1i32; }"),pre=T)
S["fields_owned"]=lambda n: f"type W = {{ {'; '.join(f'f{i}: bool' for i in range(n))} }};\n"+fn("w: W",J(n,lambda i:f"match (w.f{i}) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};"))
S["fields_owned_if"]=lambda n: f"type W = {{ {'; '.join(f'f{i}: bool' for i in range(n))} }};\n"+fn("w: W",J(n,lambda i:f"if (w.f{i}) {{ total = total + 1i32; }}"))
S["call_bool"]=lambda n: fn("r: &Rec",J(n,lambda i:"match (isOn(r)) { true => { total = 1i32; }, false => { total = 2i32; } };"),pre=T)
S["call_pipe_bool"]=lambda n: fn("r: &Rec",J(n,lambda i:"match (r |> isOn) { true => { total = 1i32; }, false => { total = 2i32; } };"),pre=T)
S["call_i32"]=lambda n: fn("r: &Rec",J(n,lambda i:f"match (num(r)) {{ {i} => {{ total = 1i32; }}, _ => {{ total = 2i32; }} }};"),pre=T)
S["call_if"]=lambda n: fn("r: &Rec",J(n,lambda i:"if (isOn(r)) { total = total + 1i32; }"),pre=T)
S["field_write"]=lambda n: fn(bp(n),J(n,lambda i:f"match (b{i}) {{ true => {{ p.x = 1i32; }}, false => {{ p.y = 2i32; }} }};"),pre="type P = { x: i32; y: i32 };\n",init="let mut p = P { x: 0i32, y: 0i32 };",end="return p.x;")
S["arith_scrutinee"]=lambda n: fn(ip(n),J(n,lambda i:f"match (x{i} + 1i32) {{ 0 => {{ total = 1i32; }}, _ => {{ total = 2i32; }} }};"))
S["cmp_scrutinee"]=lambda n: fn(ip(n),J(n,lambda i:f"match (x{i} > 1i32) {{ true => {{ total = 1i32; }}, false => {{ total = 2i32; }} }};"))
# std imports: the library's own analysis uses part of the budget
STD="import std::{List, Result, Err};\nimport std::channel::{Receiver, Sender};\nimport std::convert::{into, tryInto};\nimport std::error::formatError;\nimport std::iter::iterate;\nimport std::mutex::LockGuard;\nimport std::number::ParseError;\nimport std::option::{Option, map as mapOption};\nimport std::result::{isOk, map as mapResult};\nimport std::shared::Shared;\n"
for s in("nest04_ifs","nest08_ifs","locals30_ifs","while_boolm","arm_borrow_log","value_string","mixed_return","mixed_seq","enum_match","elseif_bools","literals_value","match_with_if_arms","calls_ifs7","fields_owned","guard_let"):
    S["std_"+s]=lambda n,f=S[s]: STD+f(n).replace(O,"")
S["std_boolm"]=lambda n: STD+fn(bp(n),J(n,BM)); S["std_i32m"]=lambda n: STD+fn(ip(n),J(n,IM)); S["std_ifs"]=lambda n: STD+fn(bp(n),J(n,IF))
# round 2: deep nesting is where head's work grows fastest
def mnest(d,inner): return "".join(f"    match (q{i}) {{ true => {{\n" for i in range(d))+inner+"    }, false => {} };\n"*d
def enest(d,inner): return "".join(f"    if (q{i}) {{}} else {{\n" for i in range(d))+inner+"    }\n"*d
SET=lambda i:f"if (b{i}) {{ total = 1i32; }}"
for p,pre in(("",""),("std_",STD)):
    for d in(12,14,15,16,17,18):
        S[f"{p}deep{d}_ifs"]=lambda n,d=d,pre=pre: pre+fn(qp(d)+bp(n),nest(d,J(n,IF)))
        S[f"{p}deep{d}_set"]=lambda n,d=d,pre=pre: pre+fn(qp(d)+bp(n),nest(d,J(n,SET)))
        S[f"{p}deepsame{d}_ifs"]=lambda n,d=d,pre=pre: pre+fn("q0: bool, "+bp(n),"    if (q0) {\n"*d+J(n,IF)+"    }\n"*d)
        S[f"{p}deepcmp{d}_ifs"]=lambda n,d=d,pre=pre: pre+fn("z: i32, "+bp(n),"    if (z > 1i32) {\n"*d+J(n,IF)+"    }\n"*d)
        S[f"{p}deepelse{d}_ifs"]=lambda n,d=d,pre=pre: pre+fn(qp(d)+bp(n),enest(d,J(n,IF)))
        S[f"{p}deepmatch{d}_ifs"]=lambda n,d=d,pre=pre: pre+fn(qp(d)+bp(n),mnest(d,J(n,IF)))
        for m in(3,8,16): S[f"{p}deep{d}_loc{m}_ifs"]=lambda n,d=d,m=m,pre=pre: pre+fn("z: i32, "+bp(n),J(m,lambda i:f"let v{i} = b{i%n};")+"    if (z > 1i32) {\n"*d+J(n,IF)+"    }\n"*d)
# round 3: normalize() charges n*log2(n)*(size of the LARGEST located value), so one long field path multiplies every state's cost
def recs(p): return "type R0 = { v: i32; on: bool };\n"+"".join(f"type R{i} = {{ v: R{i-1}; on: bool }};\n" for i in range(1,p))
def path(p): return ".v"*p
for p in(2,4,6,8,12):
    for d in(0,1,2,3,4,6,8):
        S[f"path{p}_nest{d}_alias"]=lambda n,p=p,d=d: recs(p)+fn(f"r: R{p-1}, "+qp(d)+bp(n),f"    let v = &r{path(p)};\n"+nest(d,J(n,IF))+"    total = total + *v;\n")
        S[f"path{p}_nest{d}_boolalias"]=lambda n,p=p,d=d: recs(p)+fn(f"r: R{p-1}, "+qp(d)+bp(n),f"    let v = &r{path(p-1)}.on;\n"+nest(d,J(n,IF))+"    if (*v) { total = 0i32; }\n")
        S[f"path{p}_nest{d}_refparam"]=lambda n,p=p,d=d: recs(p)+fn(f"r: &R{p-1}, "+qp(d)+bp(n),f"    let v = r{path(p-1)}.on;\n"+nest(d,J(n,IF))+"    if (v) { total = 0i32; }\n")
        S[f"path{p}_nest{d}_boolm"]=lambda n,p=p,d=d: recs(p)+fn(f"r: R{p-1}, "+qp(d)+bp(n),f"    let v = &r{path(p)};\n"+nest(d,J(n,BM))+"    total = total + *v;\n")
for d in(0,2,4,6,8,10,12,13): 
    S[f"natural_perlevel{d}"]=lambda n,d=d: fn(qp(d)+bp(n),"".join(f"    if (q{i}) {{\n"+(f"    {IF(i)}\n" if i<n else "") for i in range(d))+"    }\n"*d+J(n,IF))
    S[f"copies5_nest{d}"]=lambda n,d=d: "".join(fn(qp(d)+bp(5),nest(d,J(5,IF))).replace("probe",f"p{j}") for j in range(n))
S["deep13_ifs"]=lambda n: fn(qp(13)+bp(n),nest(13,J(n,IF)))
S["deep11_ifs"]=lambda n: fn(qp(11)+bp(n),nest(11,J(n,IF)))
# round 4: more tracked locations + one large value, shallow nesting; long text literal in a pattern
for L in(10,40,100):
    for d in(0,1,2,3):
        t="x"*L
        S[f"text{L}_nest{d}"]=lambda n,t=t,d=d: fn("s: &string, "+qp(d)+bp(n),f'    match (s) {{ "{t}" => {{\n'+nest(d,J(n,IF))+"    }, _ => { total = 1i32; } };\n")
        S[f"textafter{L}_nest{d}"]=lambda n,t=t,d=d: fn("s: &string, "+qp(d)+bp(n),f'    let k = match (s) {{ "{t}" => true, _ => false }};\n'+nest(d,J(n,IF)))
for w in(4,10,20,40):
    for p in(1,4,8):
        for d in(0,1,2,3,5):
            S[f"wide{w}_path{p}_nest{d}"]=lambda n,w=w,p=p,d=d: recs(p)+fn(f"r: R{p-1}, z: bool, "+qp(d)+bp(n),f"    let v = &r{path(p)};\n"+J(w,lambda i:f"let c{i} = &z;")+nest(d,J(n,IF))+"    total = total + *v;\n")
# round 5: how shallow can it get
for L in(60,80,150,200,400):
    for d in(0,1):
        S[f"text{L}_nest{d}"]=lambda n,t="x"*L,d=d: fn("s: &string, "+qp(d)+bp(n),f'    match (s) {{ "{t}" => {{\n'+nest(d,J(n,IF))+"    }, _ => { total = 1i32; } };\n")
for L in(20,40,80):
    for k in(4,5,6):
        S[f"textfns{L}_ifs{k}"]=lambda n,L=L,k=k: "".join(fn("s: &string, "+bp(k),f'    match (s) {{ "{"x"*L}" => {{\n'+J(k,IF)+"    }, _ => { total = 1i32; } };\n").replace("probe",f"p{j}") for j in range(n))
# called, so the program is also held to the compilability rule
S["called_deep16"]=lambda n: S["deep16_ifs"](n)+f"let r = probe({', '.join(['true']*(16+n))});\n"
S["called_deepcmp16"]=lambda n: S["deepcmp16_ifs"](n)+f"let r = probe(3i32, {', '.join(['true']*n)});\n"
S["called_text100_nest1"]=lambda n: S["text100_nest1"](n)+f"let s = \"a\";\nlet r = probe(&s, {', '.join(['true']*(1+n))});\n"
S["called_wide40_path8_nest3"]=lambda n: S["wide40_path8_nest3"](n)+"let r0 = R0 { v: 1i32, on: true };\n"+"".join(f"let r{i} = R{i} {{ v: r{i-1}, on: true }};\n" for i in range(1,8))+f"let r = probe(r7, {', '.join(['true']*(4+n))});\n"
# round 6: called programs, less depth, more tracked bool copies
for d in(4,6,8,10,12):
    for w in(4,10,20):
        S[f"called_copies{w}_nest{d}"]=lambda n,d=d,w=w: fn("z: bool, "+qp(d)+bp(n),J(w,lambda i:f"let c{i} = z;")+nest(d,J(n,IF)),call=f"let r = probe({', '.join(['true']*(1+d+n))});\n")
        S[f"called_refs{w}_nest{d}"]=lambda n,d=d,w=w: fn("z: bool, "+qp(d)+bp(n),J(w,lambda i:f"let c{i} = &z;")+nest(d,J(n,IF)),call=f"let r = probe({', '.join(['true']*(1+d+n))});\n")


BUDGET = S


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


def fams2(k, D, n, kind, m=0, flat="if"):
    T = "".join(f"type R{i} = {{ v: {'i32' if i==0 else f'R{i-1}'}; on: bool }};\n" for i in range(m))
    pre, imp = [], []
    ps = ["z: bool"] + ([f"r: R{m-1}"] if m else [])
    L = ["let mut total: i32 = 0i32;"]
    for j in range(k):
        L.append(f"let a{j} = &r{'.v'*m};" if m else f"let a{j} = &z;")
    close = []
    for i in range(D):
        if kind == "if": ps.append(f"q{i}: bool"); L.append(f"if (q{i}) {{"); close.append("}")
        elif kind == "ifelse": ps.append(f"q{i}: bool"); L.append(f"if (q{i}) {{"); close.append("} else { total = total + 2i32; }")
        elif kind == "boolm": ps.append(f"q{i}: bool"); L.append(f"match (q{i}) {{ true => {{"); close.append("}, false => { total = 2i32; } };")
        elif kind == "i32m": ps.append(f"x{i}: i32"); L.append(f"match (x{i}) {{ {i}i32 => {{"); close.append("}, _ => { total = 1i32; } };")
        elif kind == "text": ps.append(f"s{i}: &string"); L.append(f'match (s{i}) {{ "t{i}" => {{'); close.append("}, _ => { total = 1i32; } };")
        elif kind == "opt": imp.append("import std::option::Option;"); ps.append(f"o{i}: Option<i32>"); L.append(f"match (o{i}) {{ Option.Some(v{i}) => {{ total = total + v{i};"); close.append("}, Option.None => { total = 2i32; } };")
        elif kind == "enum": pre.append("enum Shape { A(i32), B(i32), C }"); ps.append(f"e{i}: Shape"); L.append(f"match (e{i}) {{ Shape.A(v{i}) => {{ total = total + v{i};"); close.append(f"}}, Shape.B(v{i}) => {{ total = v{i}; }}, Shape.C => {{ total = 0i32; }} }};")
        elif kind == "tmpres": imp.append("import std::{Result, Err};"); pre.append("function get(x: i32): Result<i32> { return Result.Ok(x); }"); L.append(f"match (get(total)) {{ Result.Ok(v{i}) => {{ total = total + v{i};"); close.append("}, Result.Err(_) => { total = 2i32; } };")
        elif kind == "tmpopt": imp.append("import std::option::Option;"); pre.append("function opt(x: i32): Option<i32> { return Option.Some(x); }"); L.append(f"match (opt(total)) {{ Option.Some(v{i}) => {{ total = total + v{i};"); close.append("}, Option.None => { total = 2i32; } };")
        elif kind == "while": L.append(f"let mut k{i} = 0i32;"); L.append(f"while (k{i} < 2i32) {{"); close.append(f"k{i} = k{i} + 1i32; }}")
        elif kind == "block": L.append("{"); close.append("}")
        elif kind == "cmp": ps.append(f"x{i}: i32"); L.append(f"if (x{i} > {i}i32) {{"); close.append("}")
        else: raise AssertionError(kind)
    for i in range(n):
        ps.append(f"b{i}: bool")
        L.append({"if": f"if (b{i}) {{ total = total + 1i32; }}", "bm": f"match (b{i}) {{ true => {{ total = total + 1i32; }}, false => {{ total = 2i32; }} }};"}[flat])
    L += close[::-1]
    if m: L.append("total = total + *a0;")
    return "\n".join(dict.fromkeys(imp)) + "\n" + T + "\n".join(dict.fromkeys(pre)) + "\nfunction probe(" + ", ".join(ps) + "): i32 {\n" + "\n".join(L) + "\nreturn total;\n}\n"


def fams4(k, D, n, kinds):
    """ci-vubhy fam4 'called': a runnable program with D scalar-match nests and n flat ifs.

    `kinds` is one kind used for every nest, or a list whose kinds cycle through the nests.
    """
    def kind_at(i):
        return kinds[i % len(kinds)] if isinstance(kinds, (list, tuple)) else kinds
    ps = ["z: bool"]; args = ["true"]
    L = ["let mut total: i32 = 0i32;"]
    for j in range(k):
        L.append(f"let a{j} = &z;")
    close = []
    for i in range(D):
        kd = kind_at(i)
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


# --------------------------------------------------------------------------- kinds (ci-iu3rx review-b/kinds.py)

_KINDS_PRE = 'import std::log;\nfunction take(s: string): void { log(s); }\n'
_KINDS_XS = (0, 1, 2, 5)


def kinds(seed):
    """ci-iu3rx review-b's generator: a match whose moving arm can never run, per input.

    Returns None for a seed whose arms do not cover every tested input; the seed list
    carries only seeds that render.
    """
    r = random.Random(seed)
    boolean = seed % 2 == 0
    lits = ['true', 'false'] if boolean else ['1', '2']
    n = r.randint(2, 6)
    A = [(r.choice(lits + ['_']), r.choice([None, None, 0, 1])) for _ in range(n)]
    if not boolean and not any(a == ('_', None) for a in A):
        A.append(('_', None))
    k = r.randrange(len(A))
    vals = lits if boolean else ['1', '2', '3']

    def pick(v, x):
        return next((i for i, (p, g) in enumerate(A) if p in (v, '_') and (g is None or g == x)), None)

    P = [(v, x, pick(v, x)) for v in vals for x in _KINDS_XS]
    if any(i is None for _, _, i in P) or any(i == k for _, _, i in P):
        return None
    arms = ', '.join(f'{p}{"" if g is None else f" if (x == {g})"} => {{ ' + ('take(s);' if i == k else f'log("{i}");') + ' }' for i, (p, g) in enumerate(A))
    return (_KINDS_PRE + f'function f(v: {"bool" if boolean else "i32"}, x: i32): void {{ let s = "a"; match (v) {{ {arms} }}; take(s); }}\n'
            + ' '.join(f'f({v}, {x});' for v, x, _ in P) + '\n')


# --------------------------------------------------------------------------- the seeds file

FAMILIES = ("budget", "genome", "fams1", "fams2", "fams4", "deadarm", "iu3rx", "kinds")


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
        return fams2(int(params[0]), int(params[1]), int(params[2]), params[3],
                     **({"flat": params[4]} if len(params) > 4 else {}))
    if family == "fams4":
        return fams4(int(params[0]), int(params[1]), int(params[2]), params[3].split("+"))
    if family == "deadarm":
        return deadarm(int(params[0]))
    if family == "kinds":
        text = kinds(int(params[0]))
        if text is None:
            raise Failure(f"kinds seed {params[0]} renders no program; pick a seed that does")
        return text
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