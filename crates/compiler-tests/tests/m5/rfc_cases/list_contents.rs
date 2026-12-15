use super::o12::{Case, check_cases};
use super::record_contents::{checked, incomplete, rejected};
use super::*;
use compiler::analysis::ownership::{Place, RetainedPlace};
use compiler::analysis::typed::ResultUseBlocker;

const CONSERVATIVE: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { }
function local(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  retain(dst, &user);
}
"####;

const DIRECT: &str = r####"
type User = { id: i32 };
function retain(dst: &mut List<&User>, source: &User): void { }
function forwarded(dst: &mut List<&User>, source: &User): void { retain(dst, source); }
function local(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  retain(dst, &user);
}
function keep(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  let view = &user;
}
function twice(dst: &mut List<&User>, a: &User, b: &User): void {
  retain(dst, a);
  retain(dst, b);
}
"####;

const FAMILY_FORMS: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function twice(dst: &mut List<&User>, a: &User, b: &User): void {
  retain(dst, a);
  retain(dst, b);
}
function grouped(dst: &mut List<&User>, source: &User): void { retain((dst), source); }
function looped(dst: &mut List<&User>, source: &User): void {
  while (true) { retain(dst, source); }
}
function keep(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  let view = &user;
}
"####;

const PAIR: &str = r####"
type User = { id: i32 };
function retain<D, S, T>(dst: D, a: S, b: T): void;
implement retain(dst: &mut List<&User>, a: &User, b: &User): void { while (true) {} }
function both(dst: &mut List<&User>, a: &User, b: &User): void { retain(dst, a, b); }
"####;

const ALONE: &str = r####"
type User = { id: i32 };
function retain<D>(dst: D): void;
implement retain(dst: &mut List<&User>): void { while (true) {} }
function forwarded(dst: &mut List<&User>): void { retain(dst); }
"####;

const ESCAPES: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function aliased(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  let alias = dst;
  retain(alias, &user);
}
function viaView(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  let view = &user;
  retain(dst, view);
}
function mixed(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, a);
  retain(dst, &user);
}
function branch(dst: &mut List<&User>, flag: bool): void {
  let user = User { id: 1 };
  if (flag) { retain(dst, &user); }
}
function constantDead(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  if (false) { retain(dst, &user); }
}
function loopLocal(dst: &mut List<&User>): void {
  while (true) {
    let user = User { id: 1 };
    retain(dst, &user);
  }
}
function viaCall(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  forward(dst, &user);
}
function forward(dst: &mut List<&User>, source: &User): void { retain(dst, source); }
"####;

const AFTER_RETAIN: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function reuse(dst: &mut List<&User>, source: &User): i32 {
  retain(dst, source);
  return source.id;
}
function reuseDst(dst: &mut List<&User>, source: &User): void {
  retain(dst, source);
  retain(dst, source);
}
"####;

const NAMED: &str = r####"
type Named = { name: string; id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&Named>, source: &Named): void { while (true) {} }
function forwarded(dst: &mut List<&Named>, source: &Named): void { retain(dst, source); }
"####;

const NESTED: &str = r####"
type Inner = { id: i32 };
type Outer = { inner: Inner; id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&Outer>, source: &Outer): void { while (true) {} }
function forwarded(dst: &mut List<&Outer>, source: &Outer): void { retain(dst, source); }
"####;

const ENUM: &str = r####"
enum Kind { A, B }
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&Kind>, source: &Kind): void { while (true) {} }
function forwarded(dst: &mut List<&Kind>, source: &Kind): void { retain(dst, source); }
"####;

const GENERIC: &str = r####"
type Box<T> = { value: T };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&Box<i32>>, source: &Box<i32>): void { while (true) {} }
function forwarded(dst: &mut List<&Box<i32>>, source: &Box<i32>): void { retain(dst, source); }
"####;

const OWNED: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<User>, source: &User): void { while (true) {} }
function forwarded(dst: &mut List<User>, source: &User): void { retain(dst, source); }
"####;

const EXCLUSIVE: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&mut User>, source: &mut User): void { while (true) {} }
function forwarded(dst: &mut List<&mut User>, source: &mut User): void { retain(dst, source); }
"####;

const SHARED_DESTINATION: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &List<&User>, source: &User): void { while (true) {} }
function forwarded(dst: &List<&User>, source: &User): void { retain(dst, source); }
"####;

const FLAG: &str = r####"
type User = { id: i32 };
function retain<D, S, F>(dst: D, source: S, flag: F): void;
implement retain(dst: &mut List<&User>, source: &User, flag: bool): void { while (true) {} }
function forwarded(dst: &mut List<&User>, source: &User, flag: bool): void { retain(dst, source, flag); }
"####;

const LOCAL_DESTINATION: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function fresh(source: &User): void {
  let mut users: List<&User> = [source];
  retain(&mut users, source);
}
"####;

const DIRECT_CALL: &str = r####"
type User = { id: i32 };
function retain(dst: &mut List<&User>, source: &User): void { }
function forwarded(dst: &mut List<&User>, source: &User): void { retain(dst, source); }
"####;

const TWO_CALLS: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function twice(dst: &mut List<&User>, a: &User, b: &User): void {
  retain(dst, a);
  retain(dst, b);
}
"####;

const LOOPED: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function looped(dst: &mut List<&User>, source: &User): void {
  while (true) { retain(dst, source); }
}
"####;

const AFTER_READ: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function reuse(dst: &mut List<&User>, source: &User): i32 {
  retain(dst, source);
  return source.id;
}
"####;

const LOOP_LOCAL: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function looped(dst: &mut List<&User>, source: &User): void {
  while (true) { retain(dst, source); }
}
function loopLocal(dst: &mut List<&User>): void {
  while (true) {
    let user = User { id: 1 };
    retain(dst, &user);
  }
}
function loopLocalReturn(dst: &mut List<&User>): void {
  while (true) {
    let user = User { id: 1 };
    retain(dst, &user);
    return;
  }
}
"####;

const OUTLIVES: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function writeAfter(dst: &mut List<&User>): void {
  let mut user = User { id: 1 };
  retain(dst, &user);
  user.id = 2;
}
function readAfter(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  retain(dst, &user);
  let n = user.id;
}
function writeBefore(dst: &mut List<&User>): void {
  let mut user = User { id: 1 };
  user.id = 2;
  retain(dst, &user);
}
function viewReadThenWrite(): void {
  let mut user = User { id: 1 };
  let view = &user;
  let n = view.id;
  user.id = 2;
}
"####;

const EXCLUSIVE_SOURCE: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function viaReborrow(dst: &mut List<&User>, source: &mut User): void {
  retain(dst, &*source);
  source.id = 2;
}
"####;

const EXCLUSIVE_PASSED: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function passed(dst: &mut List<&User>, source: &mut User): void {
  retain(dst, source);
  source.id = 2;
}
"####;

const GROUPED: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function grouped(dst: &mut List<&User>, source: &User): void { retain((dst), source); }
"####;

const OLD_CONTENTS: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function forward(dst: &mut List<&User>, source: &User): void { retain(dst, source); }
function reversed(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, &user);
  retain(dst, a);
}
function reversedViaCall(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, &user);
  forward(dst, a);
}
"####;

const ORDER: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function paramThenLocal(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, a);
  retain(dst, &user);
}
function localThenParam(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, &user);
  retain(dst, a);
}
"####;

const TWO_LOCALS: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function firstThenSecond(dst: &mut List<&User>): void {
  let one = User { id: 1 };
  let two = User { id: 2 };
  retain(dst, &one);
  retain(dst, &two);
}
function secondThenFirst(dst: &mut List<&User>): void {
  let one = User { id: 1 };
  let two = User { id: 2 };
  retain(dst, &two);
  retain(dst, &one);
}
function twoThenParam(dst: &mut List<&User>, a: &User): void {
  let one = User { id: 1 };
  let two = User { id: 2 };
  retain(dst, &two);
  retain(dst, &one);
  retain(dst, a);
}
function loopLocalThenParam(dst: &mut List<&User>, a: &User, flag: bool): void {
  let user = User { id: 1 };
  while (flag) {
    retain(dst, &user);
    retain(dst, a);
  }
}
"####;

const VIEW_BRANCHES: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function v23_viewBranches(dst: &mut List<&User>, a: &User, flag: bool): void {
  let user = User { id: 1 };
  let view = &user;
  if (flag) { retain(dst, view); } else { retain(dst, view); }
  retain(dst, a);
}
function v37_viewsOfTwo(dst: &mut List<&User>, a: &User, flag: bool): void {
  let one = User { id: 1 };
  let two = User { id: 2 };
  let v = &two;
  let w = &one;
  if (flag) { retain(dst, v); } else { retain(dst, w); }
  retain(dst, v);
  retain(dst, w);
  retain(dst, a);
}
"####;

const SPLIT_STORES: &str = r####"
function set(slot: &mut &bool, input: &bool): void { *slot = input; }
function note(flag: bool): void {}
function c1_splitThenRepair(slot: &mut &bool, input: &bool, c: bool): void {
  let flag = true;
  let view = &flag;
  if (c) { set(slot, view); } else { set(slot, view); }
  set(slot, input);
  note(c);
  note(c);
  note(c);
  note(c);
  *slot = input;
}
function c2_split3ThenRepair(slot: &mut &bool, input: &bool, c: bool, d: bool): void {
  let flag = true;
  let view = &flag;
  if (c) { set(slot, view); } else { if (d) { set(slot, view); } else { set(slot, view); } }
  set(slot, input);
  note(c);
  note(c);
  note(c);
  note(c);
  *slot = input;
}
function c3_noSplitControl(slot: &mut &bool, input: &bool, c: bool): void {
  let flag = true;
  let view = &flag;
  if (c) { note(c); } else { note(c); }
  set(slot, view);
  set(slot, input);
  note(c);
  note(c);
  note(c);
  note(c);
  *slot = input;
}
"####;

const ASSIGNED_STORES: &str = r####"
type Point = { x: i32; y: i32 };
function set(slot: &mut &bool, input: &bool): void { *slot = input; }
function remember(slot: &mut &Point, source: &Point): void { *slot = source; }
function o3_assignLocalThenCall(slot: &mut &bool, input: &bool): void {
  let flag = true;
  *slot = &flag;
  set(slot, input);
}
function r4_assignLocalThenCall(slot: &mut &Point, a: &Point): void {
  let p = Point { x: 1, y: 2 };
  *slot = &p;
  remember(slot, a);
}
function o8_branchAssign(slot: &mut &bool, input: &bool, c: bool): void {
  let flag = true;
  if (c) { *slot = &flag; }
  set(slot, input);
}
function o5_callLocalAssignLocalCall(slot: &mut &bool, input: &bool): void {
  let flag = true;
  let other = false;
  set(slot, &flag);
  *slot = &other;
  set(slot, input);
}
function o7_assignLocalCallLocalCall(slot: &mut &bool, input: &bool): void {
  let flag = true;
  let other = false;
  *slot = &flag;
  set(slot, &other);
  set(slot, input);
}
function oa_assignLocalOnly(slot: &mut &bool, input: &bool): void {
  let flag = true;
  *slot = &flag;
}
"####;

const STORE_PREMISES: &str = r####"
function set(slot: &mut &bool, input: &bool): void { *slot = input; }
function keep(slot: &mut &bool, input: &bool): void { *slot = input; }
function repaired(slot: &mut &bool, input: &bool): void {
  let flag = true;
  let view = &flag;
  set(slot, view);
  *slot = input;
  keep(slot, view);
}
function joinedSetFirst(slot: &mut &bool, input: &bool, c: bool): void {
  let flag = true;
  let view = &flag;
  if (c) { set(slot, view); } else { keep(slot, view); }
  set(slot, input);
}
function joinedKeepFirst(slot: &mut &bool, input: &bool, c: bool): void {
  let flag = true;
  let view = &flag;
  if (c) { keep(slot, view); } else { set(slot, view); }
  set(slot, input);
}
"####;

const OWNED_SOURCES: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function byValue(dst: &mut List<&User>, owned: User): void { retain(dst, &owned); }
function hop(dst: &mut List<&User>, owned: User): void {
  let view = &owned;
  retain(dst, view);
}
function oneBranch(dst: &mut List<&User>, owned: User, flag: bool): void {
  if (flag) { retain(dst, &owned); }
}
function loopOwned(dst: &mut List<&User>, owned: User, flag: bool): void {
  while (flag) { retain(dst, &owned); }
}
function loopBreak(dst: &mut List<&User>, owned: User): void {
  while (true) { retain(dst, &owned); break; }
}
"####;

const TEMPORARY_SOURCES: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function make(): User { return User { id: 1 }; }
function call(dst: &mut List<&User>): void { retain(dst, &make()); }
function literal(dst: &mut List<&User>): void { retain(dst, &User { id: 1 }); }
"####;

const PAIR_LOCAL: &str = r####"
type User = { id: i32 };
function retain<D, S, T>(dst: D, a: S, b: T): void;
implement retain(dst: &mut List<&User>, a: &User, b: &User): void { while (true) {} }
function localSecond(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, a, &user);
}
function localFirst(dst: &mut List<&User>, a: &User): void {
  let user = User { id: 1 };
  retain(dst, &user, a);
}
"####;

const LONE_LOCAL: &str = r####"
type User = { id: i32 };
function retain<D, S>(dst: D, source: S): void;
implement retain(dst: &mut List<&User>, source: &User): void { while (true) {} }
function touch<D>(dst: D): void;
implement touch(dst: &mut List<&User>): void { while (true) {} }
function loneAfterLocal(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  retain(dst, &user);
  touch(dst);
}
function loneBeforeLocal(dst: &mut List<&User>): void {
  let user = User { id: 1 };
  touch(dst);
  retain(dst, &user);
}
"####;

const NAMED_BORROW: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(): void { let a = T { name: "n", id: 1 }; let mut users: List<&T> = [&a]; let r = &mut users; }
"####;

const NAMED_LONE: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(dst: &mut List<&T>): void { touchOne(dst); }
"####;

const NAMED_FORWARDED: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(dst: &mut List<&T>, s: &T): void { touchF(dst, s); }
"####;

const NAMED_FORWARDED_PIPE: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(dst: &mut List<&T>, s: &T): void { dst |> touchF(s); }
"####;

const NAMED_DIRECT_EMPTY: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(dst: &mut List<&T>): void { touch(dst); }
"####;

const NAMED_DIRECT_PAIR: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(dst: &mut List<&T>, s: &T): void { touchTwo(dst, s); }
"####;

const NAMED_PIPED_PAIR: &str = r####"type T = { name: string; id: i32 };
function touch(dst: &mut List<&T>): void { }
function touchTwo(dst: &mut List<&T>, source: &T): void { }
function touchF<D, S>(dst: D, source: S): void;
implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }
function touchOne<D>(dst: D): void;
implement touchOne(dst: &mut List<&T>): void { while (true) {} }
function f(dst: &mut List<&T>, s: &T): void { dst |> touchTwo(s); }
"####;

macro_rules! list_parameter_text {
    ($header:literal, $f:literal) => {
        concat!(
            $header,
            "\nfunction touch(dst: &mut List<&T>): void { }\n",
            "function touchTwo(dst: &mut List<&T>, source: &T): void { }\n",
            "function touchF<D, S>(dst: D, source: S): void;\n",
            "implement touchF(dst: &mut List<&T>, source: &T): void { while (true) {} }\n",
            "function touchOne<D>(dst: D): void;\n",
            "implement touchOne(dst: &mut List<&T>): void { while (true) {} }\n",
            $f,
            "\n"
        )
    };
}

const NESTED_BORROW: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(): void { let a = T { inner: Inner { id: 1 }, id: 2 }; let mut users: List<&T> = [&a]; let r = &mut users; }"
);
const NESTED_LONE: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(dst: &mut List<&T>): void { touchOne(dst); }"
);
const NESTED_FORWARDED: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(dst: &mut List<&T>, s: &T): void { touchF(dst, s); }"
);
const NESTED_FORWARDED_PIPE: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(dst: &mut List<&T>, s: &T): void { dst |> touchF(s); }"
);
const NESTED_DIRECT_EMPTY: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(dst: &mut List<&T>): void { touch(dst); }"
);
const NESTED_DIRECT_PAIR: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(dst: &mut List<&T>, s: &T): void { touchTwo(dst, s); }"
);
const NESTED_PIPED_PAIR: &str = list_parameter_text!(
    "type Inner = { id: i32 };\ntype T = { inner: Inner; id: i32 };",
    "function f(dst: &mut List<&T>, s: &T): void { dst |> touchTwo(s); }"
);
const ENUM_BORROW: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(): void { let a = T.A; let mut users: List<&T> = [&a]; let r = &mut users; }"
);
const ENUM_LONE: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(dst: &mut List<&T>): void { touchOne(dst); }"
);
const ENUM_FORWARDED: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(dst: &mut List<&T>, s: &T): void { touchF(dst, s); }"
);
const ENUM_FORWARDED_PIPE: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(dst: &mut List<&T>, s: &T): void { dst |> touchF(s); }"
);
const ENUM_DIRECT_EMPTY: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(dst: &mut List<&T>): void { touch(dst); }"
);
const ENUM_DIRECT_PAIR: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(dst: &mut List<&T>, s: &T): void { touchTwo(dst, s); }"
);
const ENUM_PIPED_PAIR: &str = list_parameter_text!(
    "enum T { A, B }",
    "function f(dst: &mut List<&T>, s: &T): void { dst |> touchTwo(s); }"
);

const R0202_LOCAL: (&str, &str, &str) = ("R0202", "retain(dst, &user)", "&user");

#[test]
fn r1_known_conservative_rejection_of_a_callee_that_stores_nothing() {
    installed(
        "rfc_cases::list_contents::r1_known_conservative_rejection_of_a_callee_that_stores_nothing",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: CONSERVATIVE,
                        typed_stats: (440106, 56559, 12),
                        graph: (GraphCompletion::SourceRejected, (193789, 5300, 6)),
                        roots: &[rejected(
                            "local",
                            R0202_LOCAL.0,
                            R0202_LOCAL.1,
                            R0202_LOCAL.2,
                            (2752, 317, 6),
                        )],
                    }
                }],
            );
            old_root_caps(
                &request,
                &[(
                    CONSERVATIVE,
                    &[("local", (2262, 103, 3))],
                    (188363, 4204, 5),
                )],
            );
        },
    );
}

#[test]
fn direct_list_destination_checks_parameters_and_rejects_locals() {
    installed(
        "rfc_cases::list_contents::direct_list_destination_checks_parameters_and_rejects_locals",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: DIRECT,
                        typed_stats: (444898, 56932, 12),
                        graph: (GraphCompletion::SourceRejected, (198191, 6248, 6)),
                        roots: &[
                            checked("retain", (2154, 149, 1)),
                            checked("forwarded", (4520, 386, 5)),
                            rejected(
                                "local",
                                R0202_LOCAL.0,
                                R0202_LOCAL.1,
                                R0202_LOCAL.2,
                                (2826, 360, 6),
                            ),
                            checked("keep", (2717, 305, 4)),
                            checked("twice", (4979, 590, 5)),
                        ],
                    }
                }],
            );
            old_root_caps(
                &request,
                &[(
                    DIRECT,
                    &[
                        ("retain", (2066, 121, 1)),
                        ("forwarded", (1995, 86, 3)),
                        ("local", (2356, 149, 3)),
                        ("keep", (2584, 260, 4)),
                        ("twice", (2001, 90, 3)),
                    ],
                    (191296, 4541, 5),
                )],
            );
        },
    );
}

#[test]
fn family_list_destination_forms() {
    installed(
        "rfc_cases::list_contents::family_list_destination_forms",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: FAMILY_FORMS,
                            typed_stats: (448505, 57756, 12),
                            graph: (GraphCompletion::Incomplete, (198621, 6030, 7)),
                            roots: &[
                                checked("twice", (2922, 488, 5)),
                                incomplete("grouped", "retain((dst), source)", (2027, 90, 3)),
                                checked("looped", (2644, 364, 7)),
                                checked("keep", (2726, 309, 4)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: PAIR,
                            typed_stats: (439938, 56637, 12),
                            graph: (GraphCompletion::Incomplete, (194017, 5295, 5)),
                            roots: &[checked("both", (2549, 312, 5))],
                        }
                    },
                    const {
                        Case {
                            text: ALONE,
                            typed_stats: (438965, 56203, 12),
                            graph: (GraphCompletion::Incomplete, (192926, 5139, 5)),
                            roots: &[checked("forwarded", (2190, 156, 5))],
                        }
                    },
                    const {
                        Case {
                            text: AFTER_RETAIN,
                            typed_stats: (443537, 57047, 12),
                            graph: (GraphCompletion::Incomplete, (195793, 5688, 5)),
                            roots: &[
                                checked("reuse", (2547, 322, 5)),
                                checked("reuseDst", (2788, 423, 5)),
                            ],
                        }
                    },
                ],
            );
            old_root_caps(
                &request,
                &[
                    (
                        FAMILY_FORMS,
                        &[
                            ("twice", (2000, 91, 3)),
                            ("grouped", (1995, 87, 3)),
                            ("looped", (1998, 88, 5)),
                            ("keep", (2593, 264, 4)),
                        ],
                        (192037, 4424, 5),
                    ),
                    (PAIR, &[("both", (1921, 51, 3))], (188446, 4152, 5)),
                    (ALONE, &[("forwarded", (1882, 31, 3))], (187679, 4132, 5)),
                ],
            );
        },
    );
}

#[test]
fn local_sources_escape_through_every_route_to_the_list() {
    installed(
        "rfc_cases::list_contents::local_sources_escape_through_every_route_to_the_list",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: ESCAPES,
                        typed_stats: (464418, 60281, 12),
                        graph: (GraphCompletion::SourceRejected, (209258, 8101, 8)),
                        roots: &[
                            rejected(
                                "aliased",
                                "R0202",
                                "retain(alias, &user)",
                                "&user",
                                (3099, 485, 6),
                            ),
                            rejected(
                                "viaView",
                                "R0202",
                                "retain(dst, view)",
                                "&user",
                                (3091, 483, 5),
                            ),
                            rejected(
                                "mixed",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3447, 652, 6),
                            ),
                            rejected(
                                "branch",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3326, 606, 8),
                            ),
                            rejected(
                                "constantDead",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3246, 568, 8),
                            ),
                            rejected(
                                "loopLocal",
                                "R0203",
                                r####"{\n    let user = User { id: 1 };\n    retain(dst, &user);\n  }"####,
                                "&user",
                                (3182, 526, 8),
                            ),
                            rejected(
                                "viaCall",
                                "R0202",
                                "forward(dst, &user)",
                                "&user",
                                (2981, 437, 6),
                            ),
                            checked("forward", (2598, 348, 5)),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn list_destination_siblings_keep_their_outcomes_and_blockers() {
    installed(
        "rfc_cases::list_contents::list_destination_siblings_keep_their_outcomes_and_blockers",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: NAMED,
                            typed_stats: (439684, 56450, 12),
                            graph: (GraphCompletion::Incomplete, (193088, 5024, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1932, 42, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: NESTED,
                            typed_stats: (440729, 56520, 12),
                            graph: (GraphCompletion::Incomplete, (193154, 5025, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1934, 43, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: ENUM,
                            typed_stats: (439460, 56489, 12),
                            graph: (GraphCompletion::Incomplete, (192964, 5022, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1928, 40, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: FLAG,
                            typed_stats: (440216, 56601, 12),
                            graph: (GraphCompletion::Incomplete, (193289, 5034, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source, flag)",
                                (1950, 52, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: GENERIC,
                            typed_stats: (440184, 56526, 12),
                            graph: (GraphCompletion::Incomplete, (193274, 5027, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1938, 45, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: OWNED,
                            typed_stats: (439387, 56391, 12),
                            graph: (GraphCompletion::Incomplete, (192901, 5021, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1926, 39, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: EXCLUSIVE,
                            typed_stats: (439448, 56420, 12),
                            graph: (GraphCompletion::Incomplete, (193025, 5023, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1930, 41, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: SHARED_DESTINATION,
                            typed_stats: (439448, 56420, 12),
                            graph: (GraphCompletion::Incomplete, (193025, 5023, 5)),
                            roots: &[incomplete(
                                "forwarded",
                                "retain(dst, source)",
                                (1930, 41, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: GROUPED,
                            typed_stats: (439824, 56493, 12),
                            graph: (GraphCompletion::Incomplete, (193092, 5027, 5)),
                            roots: &[incomplete(
                                "grouped",
                                "retain((dst), source)",
                                (1937, 45, 3),
                            )],
                        }
                    },
                    const {
                        Case {
                            text: LOCAL_DESTINATION,
                            typed_stats: (440161, 56570, 12),
                            graph: (GraphCompletion::Incomplete, (193191, 5020, 5)),
                            roots: &[incomplete("fresh", "users", (1916, 38, 1))],
                        }
                    },
                ],
            );
            old_root_caps(
                &request,
                &[
                    (FLAG, &[("forwarded", (1917, 49, 3))], (188322, 4150, 5)),
                    (GROUPED, &[("grouped", (1905, 42, 3))], (188133, 4143, 5)),
                ],
            );
        },
    );
}

#[test]
fn list_parameter_siblings_keep_their_parent_caps_and_outcomes() {
    installed(
        "rfc_cases::list_contents::list_parameter_siblings_keep_their_parent_caps_and_outcomes",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: NAMED_BORROW,
                            typed_stats: (445171, 56903, 12),
                            graph: (GraphCompletion::Incomplete, (196848, 5203, 5)),
                            roots: &[
                                checked("touch", (2026, 91, 1)),
                                checked("touchTwo", (2070, 109, 1)),
                                incomplete("f", "users", (2328, 121, 1)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_LONE,
                            typed_stats: (445462, 56837, 12),
                            graph: (GraphCompletion::Incomplete, (196065, 5142, 5)),
                            roots: &[
                                checked("touch", (2012, 84, 1)),
                                checked("touchTwo", (2056, 102, 1)),
                                incomplete("f", "touchOne(dst)", (1967, 60, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_FORWARDED,
                            typed_stats: (445723, 56954, 12),
                            graph: (GraphCompletion::Incomplete, (196261, 5149, 5)),
                            roots: &[
                                checked("touch", (2018, 87, 1)),
                                checked("touchTwo", (2062, 105, 1)),
                                incomplete("f", "touchF(dst, s)", (1982, 67, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_FORWARDED_PIPE,
                            typed_stats: (445732, 56958, 12),
                            graph: (GraphCompletion::Incomplete, (196263, 5149, 5)),
                            roots: &[
                                checked("touch", (2018, 87, 1)),
                                checked("touchTwo", (2062, 105, 1)),
                                incomplete("f", "dst |> touchF(s)", (1984, 67, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_DIRECT_EMPTY,
                            typed_stats: (444956, 56730, 12),
                            graph: (GraphCompletion::Incomplete, (196133, 5145, 5)),
                            roots: &[
                                checked("touch", (2014, 85, 1)),
                                checked("touchTwo", (2058, 103, 1)),
                                incomplete("f", "dst", (1975, 63, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_DIRECT_PAIR,
                            typed_stats: (445178, 56796, 12),
                            graph: (GraphCompletion::Incomplete, (196330, 5153, 5)),
                            roots: &[
                                checked("touch", (2020, 88, 1)),
                                checked("touchTwo", (2064, 106, 1)),
                                incomplete("f", "dst", (1991, 71, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_PIPED_PAIR,
                            typed_stats: (445187, 56800, 12),
                            graph: (GraphCompletion::Incomplete, (196330, 5150, 5)),
                            roots: &[
                                checked("touch", (2020, 88, 1)),
                                checked("touchTwo", (2064, 106, 1)),
                                incomplete("f", "dst |> touchTwo(s)", (1991, 68, 3)),
                            ],
                        }
                    },
                ],
            );
        },
    );
}

#[test]
fn list_parameter_siblings_of_nested_records_and_enums_keep_their_parent_caps() {
    installed(
        "rfc_cases::list_contents::list_parameter_siblings_of_nested_records_and_enums_keep_their_parent_caps",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: NESTED_BORROW,
                            typed_stats: (446331, 57017, 12),
                            graph: (GraphCompletion::Incomplete, (197336, 5263, 5)),
                            roots: &[
                                checked("touch", (2030, 93, 1)),
                                checked("touchTwo", (2074, 111, 1)),
                                incomplete("f", "users", (2692, 181, 1)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_LONE,
                            typed_stats: (446523, 56907, 12),
                            graph: (GraphCompletion::Incomplete, (196131, 5143, 5)),
                            roots: &[
                                checked("touch", (2014, 85, 1)),
                                checked("touchTwo", (2058, 103, 1)),
                                incomplete("f", "touchOne(dst)", (1969, 61, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_FORWARDED,
                            typed_stats: (446783, 57024, 12),
                            graph: (GraphCompletion::Incomplete, (196327, 5150, 5)),
                            roots: &[
                                checked("touch", (2020, 88, 1)),
                                checked("touchTwo", (2064, 106, 1)),
                                incomplete("f", "touchF(dst, s)", (1984, 68, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_FORWARDED_PIPE,
                            typed_stats: (446792, 57028, 12),
                            graph: (GraphCompletion::Incomplete, (196329, 5150, 5)),
                            roots: &[
                                checked("touch", (2020, 88, 1)),
                                checked("touchTwo", (2064, 106, 1)),
                                incomplete("f", "dst |> touchF(s)", (1986, 68, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_DIRECT_EMPTY,
                            typed_stats: (446017, 56800, 12),
                            graph: (GraphCompletion::Incomplete, (196199, 5146, 5)),
                            roots: &[
                                checked("touch", (2016, 86, 1)),
                                checked("touchTwo", (2060, 104, 1)),
                                incomplete("f", "dst", (1977, 64, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_DIRECT_PAIR,
                            typed_stats: (446238, 56866, 12),
                            graph: (GraphCompletion::Incomplete, (196396, 5154, 5)),
                            roots: &[
                                checked("touch", (2022, 89, 1)),
                                checked("touchTwo", (2066, 107, 1)),
                                incomplete("f", "dst", (1993, 72, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_PIPED_PAIR,
                            typed_stats: (446247, 56870, 12),
                            graph: (GraphCompletion::Incomplete, (196396, 5151, 5)),
                            roots: &[
                                checked("touch", (2022, 89, 1)),
                                checked("touchTwo", (2066, 107, 1)),
                                incomplete("f", "dst |> touchTwo(s)", (1993, 69, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_BORROW,
                            typed_stats: (444723, 56844, 12),
                            graph: (GraphCompletion::Incomplete, (196235, 5137, 5)),
                            roots: &[
                                checked("touch", (2018, 87, 1)),
                                checked("touchTwo", (2062, 105, 1)),
                                incomplete("f", "a", (1955, 55, 1)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_LONE,
                            typed_stats: (445169, 56836, 12),
                            graph: (GraphCompletion::Incomplete, (195941, 5140, 5)),
                            roots: &[
                                checked("touch", (2008, 82, 1)),
                                checked("touchTwo", (2052, 100, 1)),
                                incomplete("f", "touchOne(dst)", (1963, 58, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_FORWARDED,
                            typed_stats: (445499, 56993, 12),
                            graph: (GraphCompletion::Incomplete, (196137, 5147, 5)),
                            roots: &[
                                checked("touch", (2014, 85, 1)),
                                checked("touchTwo", (2058, 103, 1)),
                                incomplete("f", "touchF(dst, s)", (1978, 65, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_FORWARDED_PIPE,
                            typed_stats: (445508, 56997, 12),
                            graph: (GraphCompletion::Incomplete, (196139, 5147, 5)),
                            roots: &[
                                checked("touch", (2014, 85, 1)),
                                checked("touchTwo", (2058, 103, 1)),
                                incomplete("f", "dst |> touchF(s)", (1980, 65, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_DIRECT_EMPTY,
                            typed_stats: (444663, 56729, 12),
                            graph: (GraphCompletion::Incomplete, (196009, 5143, 5)),
                            roots: &[
                                checked("touch", (2010, 83, 1)),
                                checked("touchTwo", (2054, 101, 1)),
                                incomplete("f", "dst", (1971, 61, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_DIRECT_PAIR,
                            typed_stats: (444882, 56795, 12),
                            graph: (GraphCompletion::Incomplete, (196206, 5151, 5)),
                            roots: &[
                                checked("touch", (2016, 86, 1)),
                                checked("touchTwo", (2060, 104, 1)),
                                incomplete("f", "dst", (1987, 69, 3)),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_PIPED_PAIR,
                            typed_stats: (444891, 56799, 12),
                            graph: (GraphCompletion::Incomplete, (196206, 5148, 5)),
                            roots: &[
                                checked("touch", (2016, 86, 1)),
                                checked("touchTwo", (2060, 104, 1)),
                                incomplete("f", "dst |> touchTwo(s)", (1987, 66, 3)),
                            ],
                        }
                    },
                ],
            );
        },
    );
}

#[test]
fn r1_direct_function_retain_checks_with_its_sequence() {
    pin_form(
        "rfc_cases::list_contents::r1_direct_function_retain_checks_with_its_sequence",
        const {
            Case {
                text: DIRECT_CALL,
                typed_stats: (437652, 56059, 12),
                graph: (GraphCompletion::Incomplete, (192316, 5268, 5)),
                roots: &[
                    checked("retain", (2060, 102, 1)),
                    checked("forwarded", (4332, 292, 5)),
                ],
            }
        },
        &[
            (
                "retain",
                &[
                    "0: goto 1",
                    "1: end source: &User; end dst: &mut List<&User>; goto 2",
                    "2: return",
                ],
            ),
            (
                "forwarded",
                &[
                    "0: reborrow mut dst: &mut List<&User> -> dst; goto 1",
                    "1: copy source: &User -> source; goto 2",
                    "2: retain through dst: &mut List<&User> <- source; goto 3",
                    "3: goto 4",
                    "4: goto 5",
                    "5: end source: &User; end dst: &mut List<&User>; goto 6",
                    "6: return",
                ],
            ),
        ],
    );
}

#[test]
fn r1_two_calls_check_with_their_sequence() {
    pin_form(
        "rfc_cases::list_contents::r1_two_calls_check_with_their_sequence",
        const {
            Case {
                text: TWO_CALLS,
                typed_stats: (440625, 56678, 12),
                graph: (GraphCompletion::Incomplete, (194310, 5432, 5)),
                roots: &[checked("twice", (2842, 448, 5))],
            }
        },
        &[(
            "twice",
            &[
                "0: reborrow mut dst: &mut List<&User> -> dst; goto 1",
                "1: copy a: &User -> a; goto 2",
                "2: retain through dst: &mut List<&User> <- a; goto 3",
                "3: goto 4",
                "4: reborrow mut dst: &mut List<&User> -> dst; goto 5",
                "5: copy b: &User -> b; goto 6",
                "6: retain through dst: &mut List<&User> <- b; goto 7",
                "7: goto 8",
                "8: goto 9",
                "9: end b: &User; end a: &User; end dst: &mut List<&User>; goto 10",
                "10: return",
            ],
        )],
    );
}

#[test]
fn r1_call_in_a_loop_checks_with_its_sequence() {
    pin_form(
        "rfc_cases::list_contents::r1_call_in_a_loop_checks_with_its_sequence",
        const {
            Case {
                text: LOOPED,
                typed_stats: (439563, 56453, 12),
                graph: (GraphCompletion::Incomplete, (193816, 5305, 7)),
                roots: &[checked("looped", (2558, 321, 7))],
            }
        },
        &[(
            "looped",
            &[
                "0: goto 1",
                "1: goto 2",
                "2: reborrow mut dst: &mut List<&User> -> dst; goto 3",
                "3: copy source: &User -> source; goto 4",
                "4: retain through dst: &mut List<&User> <- source; goto 5",
                "5: goto 6",
                "6: goto 7",
                "7: goto 8",
                "8: goto 9",
                "9: reborrow mut dst: &mut List<&User> -> dst; goto 10",
                "10: copy source: &User -> source; goto 11",
                "11: retain through dst: &mut List<&User> <- source; goto 5",
            ],
        )],
    );
}

#[test]
fn r1_pair_of_user_sources_checks_with_its_sequence() {
    pin_form(
        "rfc_cases::list_contents::r1_pair_of_user_sources_checks_with_its_sequence",
        const {
            Case {
                text: PAIR,
                typed_stats: (439938, 56637, 12),
                graph: (GraphCompletion::Incomplete, (194017, 5295, 5)),
                roots: &[checked("both", (2549, 312, 5))],
            }
        },
        &[(
            "both",
            &[
                "0: reborrow mut dst: &mut List<&User> -> dst; goto 1",
                "1: copy a: &User -> a; goto 2",
                "2: copy b: &User -> b; goto 3",
                "3: retain through dst: &mut List<&User> <- a, b; goto 4",
                "4: goto 5",
                "5: goto 6",
                "6: end b: &User; end a: &User; end dst: &mut List<&User>; goto 7",
                "7: return",
            ],
        )],
    );
}

#[test]
fn r1_lone_destination_checks_with_its_sequence() {
    pin_form(
        "rfc_cases::list_contents::r1_lone_destination_checks_with_its_sequence",
        const {
            Case {
                text: ALONE,
                typed_stats: (438965, 56203, 12),
                graph: (GraphCompletion::Incomplete, (192926, 5139, 5)),
                roots: &[checked("forwarded", (2190, 156, 5))],
            }
        },
        &[(
            "forwarded",
            &[
                "0: reborrow mut dst: &mut List<&User> -> dst; goto 1",
                "1: retain through dst: &mut List<&User> <- nothing; goto 2",
                "2: goto 3",
                "3: goto 4",
                "4: end dst: &mut List<&User>; goto 5",
                "5: return",
            ],
        )],
    );
}

#[test]
fn r1_source_read_after_the_call_checks_with_its_sequence() {
    pin_form(
        "rfc_cases::list_contents::r1_source_read_after_the_call_checks_with_its_sequence",
        const {
            Case {
                text: AFTER_READ,
                typed_stats: (439718, 56464, 12),
                graph: (GraphCompletion::Incomplete, (193798, 5289, 5)),
                roots: &[checked("reuse", (2515, 306, 5))],
            }
        },
        &[(
            "reuse",
            &[
                "0: reborrow mut dst: &mut List<&User> -> dst; goto 1",
                "1: copy source: &User -> source; goto 2",
                "2: retain through dst: &mut List<&User> <- source; goto 3",
                "3: goto 4",
                "4: deref source: &User; goto 5",
                "5: export source.id; goto 6",
                "6: goto 7",
                "7: end source: &User; end dst: &mut List<&User>; goto 8",
                "8: return",
            ],
        )],
    );
}

#[test]
fn r1_keep_list_parameter_without_a_call_is_pinned() {
    pin_form(
        "rfc_cases::list_contents::r1_keep_list_parameter_without_a_call_is_pinned",
        const {
            Case {
                text: DIRECT,
                typed_stats: (444898, 56932, 12),
                graph: (GraphCompletion::SourceRejected, (198191, 6248, 6)),
                roots: &[
                    rejected(
                        "local",
                        R0202_LOCAL.0,
                        R0202_LOCAL.1,
                        R0202_LOCAL.2,
                        (2826, 360, 6),
                    ),
                    checked("keep", (2717, 305, 4)),
                ],
            }
        },
        &[(
            "keep",
            &[
                "0: init user.id; goto 1",
                "1: init user; goto 2",
                "2: borrow user -> view; goto 3",
                "3: goto 4",
                "4: end view; end user.id; end user; goto 5",
                "5: end dst: &mut List<&User>; goto 6",
                "6: return",
            ],
        )],
    );
}

#[test]
fn r1_loop_body_local_source_retained_into_dst_rejects() {
    installed(
        "rfc_cases::list_contents::r1_loop_body_local_source_retained_into_dst_rejects",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: LOOP_LOCAL,
                        typed_stats: (446830, 57598, 12),
                        graph: (GraphCompletion::SourceRejected, (198338, 6107, 8)),
                        roots: &[
                            checked("looped", (2628, 356, 7)),
                            rejected(
                                "loopLocal",
                                "R0203",
                                r####"{\n    let user = User { id: 1 };\n    retain(dst, &user);\n  }"####,
                                "&user",
                                (3020, 445, 8),
                            ),
                            rejected(
                                "loopLocalReturn",
                                R0202_LOCAL.0,
                                R0202_LOCAL.1,
                                R0202_LOCAL.2,
                                (2996, 442, 8),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_stored_source_outlives_the_call_loan() {
    installed(
        "rfc_cases::list_contents::r1_stored_source_outlives_the_call_loan",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: OUTLIVES,
                        typed_stats: (450528, 58112, 12),
                        graph: (GraphCompletion::SourceRejected, (200649, 6419, 6)),
                        roots: &[
                            rejected(
                                "writeAfter",
                                "R0203",
                                "user.id = 2;",
                                "&user",
                                (2980, 431, 6),
                            ),
                            rejected(
                                "readAfter",
                                R0202_LOCAL.0,
                                R0202_LOCAL.1,
                                R0202_LOCAL.2,
                                (2966, 422, 6),
                            ),
                            rejected(
                                "writeBefore",
                                R0202_LOCAL.0,
                                R0202_LOCAL.1,
                                R0202_LOCAL.2,
                                (3062, 472, 6),
                            ),
                            checked("viewReadThenWrite", (2788, 346, 4)),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_old_contents_survive_a_later_retain() {
    installed(
        "rfc_cases::list_contents::r1_old_contents_survive_a_later_retain",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: OLD_CONTENTS,
                        typed_stats: (448308, 57870, 12),
                        graph: (GraphCompletion::SourceRejected, (198893, 6271, 6)),
                        roots: &[
                            checked("forward", (2442, 270, 5)),
                            rejected(
                                "reversed",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3287, 572, 6),
                            ),
                            rejected(
                                "reversedViaCall",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3276, 572, 6),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_local_then_parameter_reports_the_storing_call() {
    installed(
        "rfc_cases::list_contents::r1_local_then_parameter_reports_the_storing_call",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: ORDER,
                        typed_stats: (446086, 57645, 12),
                        graph: (GraphCompletion::SourceRejected, (197493, 6053, 6)),
                        roots: &[
                            rejected(
                                "paramThenLocal",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3265, 561, 6),
                            ),
                            rejected(
                                "localThenParam",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3261, 559, 6),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_two_local_stores_report_the_first_storing_call() {
    installed(
        "rfc_cases::list_contents::r1_two_local_stores_report_the_first_storing_call",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: TWO_LOCALS,
                        typed_stats: (459919, 60105, 12),
                        graph: (GraphCompletion::SourceRejected, (207040, 8345, 8)),
                        roots: &[
                            rejected(
                                "firstThenSecond",
                                "R0202",
                                "retain(dst, &one)",
                                "&one",
                                (3940, 778, 6),
                            ),
                            rejected(
                                "secondThenFirst",
                                "R0202",
                                "retain(dst, &two)",
                                "&two",
                                (3941, 778, 6),
                            ),
                            rejected(
                                "twoThenParam",
                                "R0202",
                                "retain(dst, &two)",
                                "&two",
                                (4565, 1087, 6),
                            ),
                            rejected(
                                "loopLocalThenParam",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (4223, 1037, 8),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_view_stored_on_two_branches_reports_the_first_branch_call() {
    installed(
        "rfc_cases::list_contents::r1_view_stored_on_two_branches_reports_the_first_branch_call",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: VIEW_BRANCHES,
                        typed_stats: (451985, 58737, 12),
                        graph: (GraphCompletion::SourceRejected, (205627, 9013, 7)),
                        roots: &[
                            rejected(
                                "v23_viewBranches",
                                "R0202",
                                "retain(dst, view)",
                                "&user",
                                (4562, 1228, 7),
                            ),
                            rejected(
                                "v37_viewsOfTwo",
                                "R0202",
                                "retain(dst, v)",
                                "&two",
                                (8004, 2888, 7),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_split_stores_that_repair_cost_more_and_their_parent_caps_give_resource_limit() {
    installed(
        "rfc_cases::list_contents::r1_split_stores_that_repair_cost_more_and_their_parent_caps_give_resource_limit",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: SPLIT_STORES,
                        typed_stats: (462447, 58928, 12),
                        graph: (GraphCompletion::Incomplete, (225651, 15911, 9)),
                        roots: &[
                            checked("c1_splitThenRepair", (13261, 3765, 7)),
                            checked("c2_split3ThenRepair", (17490, 5686, 9)),
                            checked("c3_noSplitControl", (11873, 3074, 7)),
                        ],
                    }
                }],
            );
            old_root_caps(
                &request,
                &[
                    (
                        SPLIT_STORES,
                        &[
                            ("c1_splitThenRepair", (11439, 3030, 7)),
                            ("c2_split3ThenRepair", (13264, 3976, 9)),
                        ],
                        (214952, 12549, 9),
                    ),
                    (
                        VIEW_BRANCHES,
                        &[
                            ("v23_viewBranches", (7198, 1162, 7)),
                            ("v37_viewsOfTwo", (11991, 2576, 7)),
                        ],
                        (207342, 7754, 7),
                    ),
                ],
            );
        },
    );
}

#[test]
fn r1_assignment_stores_report_the_assigning_statement() {
    installed(
        "rfc_cases::list_contents::r1_assignment_stores_report_the_assigning_statement",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: ASSIGNED_STORES,
                        typed_stats: (456730, 58373, 12),
                        graph: (GraphCompletion::SourceRejected, (206704, 7895, 6)),
                        roots: &[
                            rejected(
                                "o3_assignLocalThenCall",
                                "R0202",
                                "*slot = &flag;",
                                "&flag",
                                (2744, 436, 5),
                            ),
                            rejected(
                                "r4_assignLocalThenCall",
                                "R0202",
                                "*slot = &p;",
                                "&p",
                                (3308, 596, 5),
                            ),
                            rejected(
                                "o8_branchAssign",
                                "R0202",
                                "*slot = &flag;",
                                "&flag",
                                (3186, 670, 6),
                            ),
                            rejected(
                                "o5_callLocalAssignLocalCall",
                                "R0202",
                                "*slot = &other;",
                                "&other",
                                (3292, 706, 6),
                            ),
                            rejected(
                                "o7_assignLocalCallLocalCall",
                                "R0202",
                                "*slot = &flag;",
                                "&flag",
                                (3304, 708, 6),
                            ),
                            rejected(
                                "oa_assignLocalOnly",
                                "R0202",
                                "*slot = &flag;",
                                "&flag",
                                (2427, 290, 4),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_the_storing_call_is_a_premise_of_the_state() {
    installed(
        "rfc_cases::list_contents::r1_the_storing_call_is_a_premise_of_the_state",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: STORE_PREMISES,
                        typed_stats: (449691, 57587, 12),
                        graph: (GraphCompletion::SourceRejected, (203375, 7882, 7)),
                        roots: &[
                            rejected(
                                "repaired",
                                "R0202",
                                "keep(slot, view)",
                                "&flag",
                                (3218, 659, 5),
                            ),
                            rejected(
                                "joinedSetFirst",
                                "R0202",
                                "set(slot, view)",
                                "&flag",
                                (4050, 1099, 7),
                            ),
                            rejected(
                                "joinedKeepFirst",
                                "R0202",
                                "keep(slot, view)",
                                "&flag",
                                (4050, 1099, 7),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_owned_parameter_and_temporary_sources_do_not_escape() {
    installed(
        "rfc_cases::list_contents::r1_owned_parameter_and_temporary_sources_do_not_escape",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: OWNED_SOURCES,
                        typed_stats: (454439, 58639, 12),
                        graph: (GraphCompletion::SourceRejected, (202100, 6752, 8)),
                        roots: &[
                            rejected(
                                "byValue",
                                "R0202",
                                "retain(dst, &owned)",
                                "&owned",
                                (2745, 314, 6),
                            ),
                            rejected(
                                "hop",
                                "R0202",
                                "retain(dst, view)",
                                "&owned",
                                (2868, 372, 5),
                            ),
                            rejected(
                                "oneBranch",
                                "R0202",
                                "retain(dst, &owned)",
                                "&owned",
                                (3031, 459, 8),
                            ),
                            rejected(
                                "loopOwned",
                                "R0202",
                                "retain(dst, &owned)",
                                "&owned",
                                (3291, 584, 8),
                            ),
                            rejected(
                                "loopBreak",
                                "R0202",
                                "retain(dst, &owned)",
                                "&owned",
                                (2865, 376, 8),
                            ),
                        ],
                    }
                }],
            );
            check_cases(
                &request,
                &[const {
                    Case {
                        text: TEMPORARY_SOURCES,
                        typed_stats: (445121, 57120, 12),
                        graph: (GraphCompletion::Incomplete, (194911, 5182, 6)),
                        roots: &[
                            checked("make", (2388, 154, 4)),
                            incomplete("call", "make()", (1998, 63, 6)),
                            incomplete("literal", "User { id: 1 }", (1998, 63, 6)),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_pair_with_one_body_local_source_rejects() {
    installed(
        "rfc_cases::list_contents::r1_pair_with_one_body_local_source_rejects",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: PAIR_LOCAL,
                        typed_stats: (444690, 57549, 12),
                        graph: (GraphCompletion::SourceRejected, (196710, 5765, 6)),
                        roots: &[
                            rejected(
                                "localSecond",
                                "R0202",
                                "retain(dst, a, &user)",
                                "&user",
                                (2958, 415, 6),
                            ),
                            rejected(
                                "localFirst",
                                "R0202",
                                "retain(dst, &user, a)",
                                "&user",
                                (2956, 414, 6),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_lone_destination_keeps_a_stored_local_rejected() {
    installed(
        "rfc_cases::list_contents::r1_lone_destination_keeps_a_stored_local_rejected",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: LONE_LOCAL,
                        typed_stats: (448367, 57661, 12),
                        graph: (GraphCompletion::SourceRejected, (198599, 5887, 6)),
                        roots: &[
                            rejected(
                                "loneAfterLocal",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3087, 475, 6),
                            ),
                            rejected(
                                "loneBeforeLocal",
                                "R0202",
                                "retain(dst, &user)",
                                "&user",
                                (3096, 478, 6),
                            ),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_caller_provided_exclusive_source_stops_typed() {
    installed(
        "rfc_cases::list_contents::r1_caller_provided_exclusive_source_stops_typed",
        |request| {
            for (module, stats, pending, findings) in [
                (
                    EXCLUSIVE_SOURCE,
                    (436807, 55788, 12),
                    &[(ResultUseBlocker::Storage, "source.id = 2;")][..],
                    &[][..],
                ),
                (
                    EXCLUSIVE_PASSED,
                    (435983, 55577, 12),
                    &[
                        (ResultUseBlocker::TypedInput, "retain(dst, source)"),
                        (ResultUseBlocker::Storage, "source.id = 2;"),
                    ][..],
                    &[("R0300", "retain(dst, source)")][..],
                ),
            ] {
                fs::write(&request.entry, format!("{IMPORTS}\n{module}")).unwrap();
                for test_mode in [false, true] {
                    let request = InstalledRequest {
                        test_mode,
                        ..request.clone()
                    };
                    let graph = loader::load_installed(request).unwrap();
                    let typed = analyze_typed(&graph, AnalysisLimits::default())
                        .expect_finished("the typed run finishes");
                    assert_eq!(typed.completion(), TypedCompletion::Incomplete);
                    crate::limit::assert_stats(&typed, statistics(stats), "");
                    assert!(typed.receipt().is_none());
                    let blockers: Vec<_> = typed
                        .result_use()
                        .unwrap()
                        .pending()
                        .iter()
                        .map(|p| (p.blocker, text(&p.site)))
                        .collect();
                    let pending: Vec<_> =
                        pending.iter().map(|(b, s)| (*b, s.to_string())).collect();
                    assert_eq!(blockers, pending);
                    let body_findings: Vec<_> = typed
                        .bodies()
                        .findings()
                        .iter()
                        .map(|f| (f.kind.code(), text(&f.site)))
                        .collect();
                    let findings: Vec<_> =
                        findings.iter().map(|(c, s)| (*c, s.to_string())).collect();
                    assert_eq!(body_findings, findings);
                    let (exact, short) = limits(statistics(stats));
                    let replay =
                        crate::limit::measured("analyze_typed", "replay", exact, |limits| {
                            analyze_typed(&graph, limits).expect_finished("the typed run finishes")
                        });
                    assert_eq!(replay.completion(), TypedCompletion::Incomplete);
                    assert_eq!(replay.statistics(), typed.statistics());
                    for short in short {
                        let limited = analyze_typed(&graph, short);
                        crate::limit::assert_typed_limit(&limited);
                    }
                }
            }
        },
    );
}

fn pin_form(test: &'static str, case: Case, sequences: &[(&str, &[&str])]) {
    installed(test, |request| {
        check_cases(&request, std::slice::from_ref(&case));
        fs::write(&request.entry, format!("{IMPORTS}\n{}", case.text)).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed.receipt().unwrap();
            let module = super::o12::application(&graph);
            let whole = analyze_ownership(&receipt, AnalysisLimits::default())
                .expect_finished("the ownership run finishes");
            for (name, expected) in sequences {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| {
                        d.id.kind == DeclarationKind::Function && d.name.as_deref() == Some(*name)
                    })
                    .unwrap();
                let targeted =
                    lower_body(&receipt, module, &declaration.id, AnalysisLimits::default())
                        .unwrap()
                        .expect_finished("the body lowering finishes");
                assert_eq!(targeted.completion(), Completion::Checked, "{name}");
                assert_eq!(&sequence(targeted.mir().unwrap()), expected, "{name}");
                let root = whole
                    .roots()
                    .iter()
                    .find(|r| r.site().module == &module.key && r.site().node == declaration.node)
                    .unwrap();
                assert_eq!(root.ordinary_completion(), Completion::Checked, "{name}");
                assert_eq!(&sequence(root.ordinary_mir().unwrap()), expected, "{name}");
            }
        }
    });
}

pub(super) type OldCaps<'a> = (&'a str, &'a [(&'a str, Triple)], Triple);

pub(super) const NO_GRAPH_CAP: Triple = (0, 0, 0);

pub(super) fn old_root_caps(request: &InstalledRequest, olds: &[OldCaps<'_>]) {
    for (text, roots, whole) in olds {
        fs::write(&request.entry, format!("{IMPORTS}\n{text}")).unwrap();
        for test_mode in [false, true] {
            let request = InstalledRequest {
                test_mode,
                ..request.clone()
            };
            let graph = loader::load_installed(request).unwrap();
            let typed = analyze_typed(&graph, AnalysisLimits::default())
                .expect_finished("the typed run finishes");
            let receipt = typed.receipt().unwrap();
            let module = super::o12::application(&graph);
            if *whole != NO_GRAPH_CAP {
                let (old, _) = limits(statistics(*whole));
                crate::limit::assert_graph_limit(&analyze_ownership(&receipt, old));
            }
            for (name, old) in *roots {
                let declaration = module
                    .declarations
                    .iter()
                    .find(|d| match *name {
                        "expect" => d.id.kind == DeclarationKind::Expectation,
                        name => {
                            d.id.kind == DeclarationKind::Function
                                && d.name.as_deref() == Some(name)
                        }
                    })
                    .unwrap();
                let (old, _) = limits(statistics(*old));
                let limited = if *name == "expect" {
                    lower_root(
                        &receipt,
                        module,
                        compiler::analysis::scalars::BodyOwner::Declaration(&declaration.id),
                        old,
                    )
                } else {
                    lower_body(&receipt, module, &declaration.id, old)
                }
                .unwrap();
                crate::limit::assert_body_limit(&limited);
            }
        }
    }
}

fn place(place: &Place<'_>) -> String {
    let root = String::from_utf8_lossy(place.root.span.bytes()).into_owned();
    match place.field() {
        Some(field) => format!("{root}.{}", field.name.as_deref().unwrap()),
        None => root,
    }
}

fn destination(destination: &RetainedPlace<'_>) -> String {
    match destination {
        RetainedPlace::Local(value) => format!("local {}", place(value)),
        RetainedPlace::ThroughParameter(value) => format!("through {}", place(value)),
        other => panic!("unexpected destination {other:?}"),
    }
}

fn terminator(terminator: &Terminator) -> String {
    match terminator {
        Terminator::Goto(next) => format!("goto {next}"),
        Terminator::Branch { yes, no } => format!("branch {yes} {no}"),
        Terminator::Return => "return".to_string(),
        other => panic!("unexpected terminator {other:?}"),
    }
}

pub(super) fn sequence(mir: &Mir<'_>) -> Vec<String> {
    let mut events = Vec::new();
    for (index, block) in mir.blocks.iter().enumerate() {
        let action = match &block.operation {
            Operation::None => String::new(),
            Operation::Initialize(value) => format!("init {}", place(value)),
            Operation::Copy {
                from,
                into: Some(into),
            } => format!("copy {} -> {}", place(from), place(into)),
            Operation::Reborrow {
                parent,
                holder,
                exclusive,
            } => format!(
                "reborrow{} {} -> {}",
                if *exclusive { " mut" } else { "" },
                place(parent),
                place(holder)
            ),
            Operation::Borrow {
                source,
                holder,
                exclusive,
            } => format!(
                "borrow{} {} -> {}",
                if *exclusive { " mut" } else { "" },
                place(source),
                place(holder)
            ),
            Operation::CallRetaining {
                destination: to,
                input,
                ..
            } => format!("retain {} <- {}", destination(to), place(input)),
            Operation::CallRetainingNoInput {
                destination: to, ..
            } => format!("retain {} <- nothing", destination(to)),
            Operation::CallRetainingPair {
                destination: to,
                inputs,
                ..
            } => format!(
                "retain {} <- {}, {}",
                destination(to),
                place(&inputs[0]),
                place(&inputs[1])
            ),
            Operation::Dereference(value) => format!("deref {}", place(value)),
            Operation::Export(value) => format!("export {}", place(value)),
            Operation::Cleanup(actions) => {
                let ends: Vec<_> = actions
                    .iter()
                    .map(|action| match action {
                        Obligation::EndStorage(value) => format!("end {}", place(value)),
                        other => panic!("unexpected cleanup {other:?}"),
                    })
                    .collect();
                ends.join("; ")
            }
            other => panic!("unexpected operation {}", &format!("{other:?}")[..40]),
        };
        let line = if action.is_empty() {
            terminator(&block.terminator)
        } else {
            format!("{action}; {}", terminator(&block.terminator))
        };
        events.push(format!("{index}: {line}"));
    }
    events
}

const LIST_REFERENCE_PARAMETERS: &str = r####"
type User = { id: i32 };
function keep(users: List<&User>): void { }
function keepThree(a: List<&User>, b: List<&User>, c: List<&User>): void { }
"####;

#[test]
fn list_reference_parameter_charges_its_insert() {
    installed(
        "rfc_cases::list_contents::list_reference_parameter_charges_its_insert",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: LIST_REFERENCE_PARAMETERS,
                        typed_stats: (437182, 56005, 12),
                        graph: (GraphCompletion::Incomplete, (191570, 5079, 5)),
                        roots: &[
                            checked("keep", (1939, 44, 1)),
                            checked("keepThree", (2014, 68, 1)),
                        ],
                    }
                }],
            );
            old_root_caps(
                &request,
                &[(
                    LIST_REFERENCE_PARAMETERS,
                    &[("keep", (1912, 44, 1)), ("keepThree", (1985, 68, 1))],
                    (186623, 4198, 5),
                )],
            );
        },
    );
}

#[test]
fn list_roots_pre_charge_caps_now_give_resource_limit() {
    installed(
        "rfc_cases::list_contents::list_roots_pre_charge_caps_now_give_resource_limit",
        |request| {
            old_root_caps(
                &request,
                &[(
                    OUTLIVES,
                    &[("viewReadThenWrite", (2761, 346, 4))],
                    NO_GRAPH_CAP,
                )],
            );
        },
    );
}
