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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[rejected(
                            "local",
                            R0202_LOCAL.0,
                            R0202_LOCAL.1,
                            R0202_LOCAL.2,
                        )],
                    }
                }],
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            checked("retain"),
                            checked("forwarded"),
                            rejected("local", R0202_LOCAL.0, R0202_LOCAL.1, R0202_LOCAL.2),
                            checked("keep"),
                            checked("twice"),
                        ],
                    }
                }],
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
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("twice"),
                                incomplete("grouped", "retain((dst), source)"),
                                checked("looped"),
                                checked("keep"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[checked("both")],
                        }
                    },
                    const {
                        Case {
                            text: ALONE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[checked("forwarded")],
                        }
                    },
                    const {
                        Case {
                            text: AFTER_RETAIN,
                            graph: GraphCompletion::Incomplete,
                            roots: &[checked("reuse"), checked("reuseDst")],
                        }
                    },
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("aliased", "R0202", "retain(alias, &user)", "&user"),
                            rejected("viaView", "R0202", "retain(dst, view)", "&user"),
                            rejected("mixed", "R0202", "retain(dst, &user)", "&user"),
                            rejected("branch", "R0202", "retain(dst, &user)", "&user"),
                            rejected("constantDead", "R0202", "retain(dst, &user)", "&user"),
                            rejected(
                                "loopLocal",
                                "R0203",
                                r####"{\n    let user = User { id: 1 };\n    retain(dst, &user);\n  }"####,
                                "&user",
                            ),
                            rejected("viaCall", "R0202", "forward(dst, &user)", "&user"),
                            checked("forward"),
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
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: NESTED,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: ENUM,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: FLAG,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source, flag)")],
                        }
                    },
                    const {
                        Case {
                            text: GENERIC,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: OWNED,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: EXCLUSIVE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: SHARED_DESTINATION,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("forwarded", "retain(dst, source)")],
                        }
                    },
                    const {
                        Case {
                            text: GROUPED,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("grouped", "retain((dst), source)")],
                        }
                    },
                    const {
                        Case {
                            text: LOCAL_DESTINATION,
                            graph: GraphCompletion::Incomplete,
                            roots: &[incomplete("fresh", "users")],
                        }
                    },
                ],
            );
        },
    );
}

#[test]
fn list_parameter_siblings_keep_their_outcomes() {
    installed(
        "rfc_cases::list_contents::list_parameter_siblings_keep_their_outcomes",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: NAMED_BORROW,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "users"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_LONE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "touchOne(dst)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_FORWARDED,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "touchF(dst, s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_FORWARDED_PIPE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst |> touchF(s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_DIRECT_EMPTY,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_DIRECT_PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NAMED_PIPED_PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst |> touchTwo(s)"),
                            ],
                        }
                    },
                ],
            );
        },
    );
}

#[test]
fn list_parameter_siblings_of_nested_records_and_enums_keep_their_outcomes() {
    installed(
        "rfc_cases::list_contents::list_parameter_siblings_of_nested_records_and_enums_keep_their_outcomes",
        |request| {
            check_cases(
                &request,
                &[
                    const {
                        Case {
                            text: NESTED_BORROW,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "users"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_LONE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "touchOne(dst)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_FORWARDED,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "touchF(dst, s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_FORWARDED_PIPE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst |> touchF(s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_DIRECT_EMPTY,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_DIRECT_PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: NESTED_PIPED_PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst |> touchTwo(s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_BORROW,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "users"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_LONE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "touchOne(dst)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_FORWARDED,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "touchF(dst, s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_FORWARDED_PIPE,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst |> touchF(s)"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_DIRECT_EMPTY,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_DIRECT_PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst"),
                            ],
                        }
                    },
                    const {
                        Case {
                            text: ENUM_PIPED_PAIR,
                            graph: GraphCompletion::Incomplete,
                            roots: &[
                                checked("touch"),
                                checked("touchTwo"),
                                incomplete("f", "dst |> touchTwo(s)"),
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
                graph: GraphCompletion::Incomplete,
                roots: &[checked("retain"), checked("forwarded")],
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
                graph: GraphCompletion::Incomplete,
                roots: &[checked("twice")],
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
                graph: GraphCompletion::Incomplete,
                roots: &[checked("looped")],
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
                graph: GraphCompletion::Incomplete,
                roots: &[checked("both")],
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
                graph: GraphCompletion::Incomplete,
                roots: &[checked("forwarded")],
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
                graph: GraphCompletion::Incomplete,
                roots: &[checked("reuse")],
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
                graph: GraphCompletion::SourceRejected,
                roots: &[
                    rejected("local", R0202_LOCAL.0, R0202_LOCAL.1, R0202_LOCAL.2),
                    checked("keep"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            checked("looped"),
                            rejected(
                                "loopLocal",
                                "R0203",
                                r####"{\n    let user = User { id: 1 };\n    retain(dst, &user);\n  }"####,
                                "&user",
                            ),
                            rejected(
                                "loopLocalReturn",
                                R0202_LOCAL.0,
                                R0202_LOCAL.1,
                                R0202_LOCAL.2,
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("writeAfter", "R0203", "user.id = 2;", "&user"),
                            rejected("readAfter", R0202_LOCAL.0, R0202_LOCAL.1, R0202_LOCAL.2),
                            rejected("writeBefore", R0202_LOCAL.0, R0202_LOCAL.1, R0202_LOCAL.2),
                            checked("viewReadThenWrite"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            checked("forward"),
                            rejected("reversed", "R0202", "retain(dst, &user)", "&user"),
                            rejected("reversedViaCall", "R0202", "retain(dst, &user)", "&user"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("paramThenLocal", "R0202", "retain(dst, &user)", "&user"),
                            rejected("localThenParam", "R0202", "retain(dst, &user)", "&user"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("firstThenSecond", "R0202", "retain(dst, &one)", "&one"),
                            rejected("secondThenFirst", "R0202", "retain(dst, &two)", "&two"),
                            rejected("twoThenParam", "R0202", "retain(dst, &two)", "&two"),
                            rejected("loopLocalThenParam", "R0202", "retain(dst, &user)", "&user"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("v23_viewBranches", "R0202", "retain(dst, view)", "&user"),
                            rejected("v37_viewsOfTwo", "R0202", "retain(dst, v)", "&two"),
                        ],
                    }
                }],
            );
        },
    );
}

#[test]
fn r1_split_stores_that_repair_check_and_the_graph_stays_incomplete() {
    installed(
        "rfc_cases::list_contents::r1_split_stores_that_repair_check_and_the_graph_stays_incomplete",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: SPLIT_STORES,
                        graph: GraphCompletion::Incomplete,
                        roots: &[
                            checked("c1_splitThenRepair"),
                            checked("c2_split3ThenRepair"),
                            checked("c3_noSplitControl"),
                        ],
                    }
                }],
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("o3_assignLocalThenCall", "R0202", "*slot = &flag;", "&flag"),
                            rejected("r4_assignLocalThenCall", "R0202", "*slot = &p;", "&p"),
                            rejected("o8_branchAssign", "R0202", "*slot = &flag;", "&flag"),
                            rejected(
                                "o5_callLocalAssignLocalCall",
                                "R0202",
                                "*slot = &other;",
                                "&other",
                            ),
                            rejected(
                                "o7_assignLocalCallLocalCall",
                                "R0202",
                                "*slot = &flag;",
                                "&flag",
                            ),
                            rejected("oa_assignLocalOnly", "R0202", "*slot = &flag;", "&flag"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("repaired", "R0202", "keep(slot, view)", "&flag"),
                            rejected("joinedSetFirst", "R0202", "set(slot, view)", "&flag"),
                            rejected("joinedKeepFirst", "R0202", "keep(slot, view)", "&flag"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("byValue", "R0202", "retain(dst, &owned)", "&owned"),
                            rejected("hop", "R0202", "retain(dst, view)", "&owned"),
                            rejected("oneBranch", "R0202", "retain(dst, &owned)", "&owned"),
                            rejected("loopOwned", "R0202", "retain(dst, &owned)", "&owned"),
                            rejected("loopBreak", "R0202", "retain(dst, &owned)", "&owned"),
                        ],
                    }
                }],
            );
            check_cases(
                &request,
                &[const {
                    Case {
                        text: TEMPORARY_SOURCES,
                        graph: GraphCompletion::Incomplete,
                        roots: &[
                            checked("make"),
                            incomplete("call", "make()"),
                            incomplete("literal", "User { id: 1 }"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("localSecond", "R0202", "retain(dst, a, &user)", "&user"),
                            rejected("localFirst", "R0202", "retain(dst, &user, a)", "&user"),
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
                        graph: GraphCompletion::SourceRejected,
                        roots: &[
                            rejected("loneAfterLocal", "R0202", "retain(dst, &user)", "&user"),
                            rejected("loneBeforeLocal", "R0202", "retain(dst, &user)", "&user"),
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
            for (module, pending, findings) in [
                (
                    EXCLUSIVE_SOURCE,
                    &[(ResultUseBlocker::Storage, "source.id = 2;")][..],
                    &[][..],
                ),
                (
                    EXCLUSIVE_PASSED,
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
            Operation::Dereference { from: value, .. } => format!("deref {}", place(value)),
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
fn list_reference_parameter_checks_its_roots() {
    installed(
        "rfc_cases::list_contents::list_reference_parameter_checks_its_roots",
        |request| {
            check_cases(
                &request,
                &[const {
                    Case {
                        text: LIST_REFERENCE_PARAMETERS,
                        graph: GraphCompletion::Incomplete,
                        roots: &[checked("keep"), checked("keepThree")],
                    }
                }],
            );
        },
    );
}
