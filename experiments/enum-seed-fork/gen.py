import itertools, os, shutil
shutil.rmtree("p", ignore_errors=True); os.mkdir("p")
HEAD = """import std::result::Result;
type E = { code: i32 };
function eat(r: Result<i32, E>): i32 { return match (r) { Result.Ok(v) => v, Result.Err(e) => 0, }; }
"""
# name: (imports, decls, type, mk-expr, exhaustive pattern list)
D = {
 "c2": ("", "enum C { Red, Green }", "C", "C.Red", ["C.Red","C.Green"]),
 "t3": ("", "enum T { A, B, Z }", "T", "T.A", ["T.A","T.B","T.Z"]),
 "single": ("", "enum U { Only }", "U", "U.Only", ["U.Only"]),
 "payload": ("", "enum S { Circle(i32), Empty }", "S", "S.Empty", ["S.Circle(k)","S.Empty"]),
 "record_payload": ("", "enum R { At { n: i32 }, Gone }", "R", "R.Gone", ["R.At { n }","R.Gone"]),
 "option": ("import std::option::Option;\n", "", "Option<i32>", "Option.None", ["Option.Some(k)","Option.None"]),
 "option_enum": ("import std::option::Option;\n", "enum C { Red, Green }", "Option<C>", "Option.None", ["Option.Some(C.Red)","Option.Some(C.Green)","Option.None"]),
 "enum_in_enum": ("", "enum C { Red, Green }\nenum W { In(C), Out }", "W", "W.Out", ["W.In(C.Red)","W.In(C.Green)","W.Out"]),
 "enum_in_enum_coarse": ("", "enum C { Red, Green }\nenum W { In(C), Out }", "W", "W.Out", ["W.In(x)","W.Out"]),
 "generic": ("", "enum G<T> { Full(T), Bare }", "G<i32>", "G.Bare", ["G.Full(k)","G.Bare"]),
 "list_payload": ("import std::List;\n", "enum L { Many(List<i32>), Nil }", "L", "L.Nil", ["L.Many(k)","L.Nil"]),
 "string_payload": ("", "enum N { Name(string), Anon }", "N", "N.Anon", ["N.Name(k)","N.Anon"]),
 "never_variant": ("", "enum N { Dead(never), Live }", "N", "N.Live", ["N.Dead(x)","N.Live"]),
 "nested_never": ("", "enum I { Dead(never), Live }\nenum O { A(I), B }", "O", "O.B", ["O.A(I.Live)","O.B"]),
 "nested_never_full": ("", "enum I { Dead(never), Live }\nenum O { A(I), B }", "O", "O.B", ["O.A(I.Dead(x))","O.A(I.Live)","O.B"]),
 "never_in_tuple": ("", "enum N { Dead(never, i32), Live, Other }", "N", "N.Live", ["N.Dead(x, y)","N.Live","N.Other"]),
 "never_in_record": ("", "type H = { gone: never; };\nenum N { Dead(H), Live, Other }", "N", "N.Live", ["N.Dead(x)","N.Live","N.Other"]),
 "empty_enum_payload": ("", "enum Z {}\nenum N { Dead(Z), Live, Other }", "N", "N.Live", ["N.Dead(x)","N.Live","N.Other"]),
 "result_holding": ("", "enum H { Held(Result<i32, E>), Free }", "H", "H.Free", ["H.Held(h)","H.Free"]),
}
A = "a = eat(r);"
def m(x, arms): return "match (%s) { %s };" % (x, " ".join("%s => { %s }," % (p, b) for p,b in arms))
def shapes(x, P):
    out = {}
    n = len(P)
    one = lambda i, body=A, other="": [(P[i], body), ("_", other)]
    if n > 1:
        for i in range(min(n,3)):
            out[f"wild_complement{i}"] = m(x, one(i)) + m(x, one(i, "", A))
        out["two_singles"] = m(x, one(0)) + m(x, one(1))
        out["two_singles_rev"] = m(x, one(n-1)) + m(x, one(0))
        out["all_but_one_wild"] = "".join(m(x, one(i)) for i in range(n))
        out["exhaustive_complement"] = m(x, [(p, A if i == 0 else "") for i,p in enumerate(P)]) + m(x, [(p, "" if i == 0 else A) for i,p in enumerate(P)])
        out["exhaustive_same_twice"] = m(x, [(p, A if i == 0 else "") for i,p in enumerate(P)]) + m(x, [(p, A if i == 0 else "") for i,p in enumerate(P)])
        out["all_but_last"] = m(x, [(p, A if i < n-1 else "") for i,p in enumerate(P)])
        out["early_return"] = m(x, one(0, "return eat(r);")) + m(x, one(0, "return 0;", "return eat(r);"))
        out["early_return_exhaustive"] = m(x, [(p, "return eat(r);" if i==0 else "") for i,p in enumerate(P)]) + m(x, [(p, "return 0;" if i==0 else "return eat(r);") for i,p in enumerate(P)])
        out["guard_complement"] = m(x, [(P[0]+" if b", A), ("_","")]) + m(x, [(P[0]+" if b",""), ("_", A)])
        out["guard_split_first"] = m(x, [(P[0]+" if b", A)] + [(p, A) for p in P])
        out["between"] = m(x, one(0, "a = 1;")) + A + m(x, one(0, "a = 2;"))
        out["nested_same"] = m(x, [(P[0], m(x, one(0))), ("_", A)])
        out["nested_same_other"] = m(x, [(P[0], m(x, one(1))), ("_", A)])
        out["nested_complement"] = m(x, [(P[0], ""), ("_", m(x, one(0, "", A)))])
    out["all_arms"] = m(x, [(p, A) for p in P])
    out["all_then_wild"] = m(x, [(p, A) for p in P] + [("_", "")])
    out["all_then_wild_after"] = m(x, [(p, "") for p in P] + [("_", "a = 9;")]) + A
    out["wild_only_after_all_two"] = m(x, [(p, A) for p in P] + [("_", "")]) + "a = a + 1;"
    out["twice_noop_then_eat"] = m(x, [(p, "") for p in P]) + m(x, [(p, "") for p in P]) + A
    out["loop_pure"] = "let mut i: i32 = 0; while (i < 2) { " + m(x, [(P[0], "i = i + 1;"), ("_", "i = i + 2;")] if n>1 else [(P[0], "i = i + 1;")]) + " } " + A
    if n > 1:
        out["loop_consume"] = "let mut i: i32 = 0; while (i < 1) { " + m(x, one(0)) + " i = i + 1; } " + m(x, one(0, "", A))
    return out
SRC = {
 "own":      lambda t,mk: (f"v: {t}", "", "v"),
 "amp_own":  lambda t,mk: (f"v: {t}", "", "&v"),
 "ref":      lambda t,mk: (f"v: &{t}", "", "v"),
 "local_amp":lambda t,mk: ("z: i32", f"let v = mk();", "&v"),
 "local_own":lambda t,mk: ("z: i32", f"let v = mk();", "v"),
 "copy_amp": lambda t,mk: (f"w: {t}", "let v = w;", "&v"),
 "field_amp":lambda t,mk: ("h: Hold", "", "&h.v"),
 "call":     lambda t,mk: ("z: i32", "", "mk()"),
 "lit_amp":  lambda t,mk: ("z: i32", f"let v: {t} = {MK};", "&v"),
 "lit_own":  lambda t,mk: ("z: i32", f"let v: {t} = {MK};", "v"),
 "assign_amp": lambda t,mk: ("z: i32", f"let mut v = mk(); v = mk();", "&v"),
 "forgot_amp": lambda t,mk: ("z: i32", "let mut v = mk(); touch(&mut v);", "&v"),
 "mutref":     lambda t,mk: (f"v: &mut {t}", "", "v"),
 "loop_assign":lambda t,mk: ("z: i32", "let mut v = mk(); let mut j: i32 = 0; while (j < 1) { v = mk(); j = j + 1; }", "&v"),
}
count=0
for (dn,(imp,decls,t,mk,P)), (sn,src) in itertools.product(D.items(), SRC.items()):
    MK = mk
    globals()["MK"] = mk
    formal, pre, x = src(t, mk)
    for hn, body in shapes(x, P).items():
        extra = f"type Hold = {{ v: {t}; }};\n" if sn == "field_amp" else ""
        mkf = f"function mk(): {t} {{ return {mk}; }}\n" if sn in ("local_amp","local_own","call","assign_amp","forgot_amp","loop_assign") else ""
        if sn == "forgot_amp": mkf += f"function touch(x: &mut {t}): void {{}}\n"
        text = imp + HEAD + decls + "\n" + extra + mkf + f"function f({formal}, b: bool, r: Result<i32, E>): i32 {{\n  let mut a: i32 = 0;\n  {pre}\n  {body}\n  return a;\n}}\n"
        open(f"p/{dn}__{sn}__{hn}.rill","w").write(text); count+=1
print(count)
