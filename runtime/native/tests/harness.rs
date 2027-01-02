use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, OnceLock};

const STARTUP: &str = r#"
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <unistd.h>
#include <sys/mman.h>

#ifndef RILL_STACK_SIZE_BYTES
#define RILL_STACK_SIZE_BYTES (1024 * 1024)
#endif

const uint64_t rill_stack_size = RILL_STACK_SIZE_BYTES;

#ifdef CHECKING
void rill_rt_entry_stack_region(uintptr_t *low, uintptr_t *high);
#endif

void rill_rt_write_line(const uint8_t *ptr, size_t len);
_Noreturn void rill_rt_panic(const uint8_t *ptr, size_t len);
uint8_t *rill_rt_allocate(size_t size, size_t align);
uint8_t *rill_rt_grow(uint8_t *ptr, size_t old_size, size_t align, size_t new_size);
void rill_rt_release(uint8_t *ptr, size_t size, size_t align);
size_t rill_rt_arg_count(void);
const uint8_t *rill_rt_arg(size_t index, size_t *len);
size_t rill_rt_env_count(void);
const uint8_t *rill_rt_env(size_t index, size_t *len);
void *rill_rt_inputs_capture(void);
void *rill_rt_args_decode(const void *inputs, uint8_t *error);
const uint8_t *rill_rt_list_w24_get(const void *list, uint64_t index);
void rill_rt_list_w24_dispose(void *list, void (*drop)(uint8_t *slot));

#define LINE(text) rill_rt_write_line((const uint8_t *)(text), strlen(text))

static volatile uint8_t sink;

#ifdef CHECKING
__attribute__((noinline))
static void recurse_near_end(uintptr_t low, uintptr_t distance) {
    volatile uint8_t local = 0;
    uintptr_t current = (uintptr_t)&local;
    if (current - low <= distance) {
        LINE("near the end");
    } else {
        recurse_near_end(low, distance);
    }
    sink = local;
}

static void describe_stack(const char *label) {
    volatile uint8_t local = 0;
    uintptr_t low, high;
    rill_rt_entry_stack_region(&low, &high);
    uintptr_t at = (uintptr_t)&local;
    char text[128];
    snprintf(text, sizeof text, "%s %s %zu", label, at >= low && at < high ? "inside" : "outside", (size_t)(high - low));
    LINE(text);
}
#endif

static int mode_is(const char *name) {
    size_t len;
    const uint8_t *arg = rill_rt_arg(1, &len);
    return len == strlen(name) && memcmp(arg, name, len) == 0;
}

static void drop_slot(uint8_t *slot) {
    const uint8_t *pointer = *(const uint8_t **)slot;
    size_t length = ((size_t *)slot)[1];
    size_t capacity = ((size_t *)slot)[2];
    rill_rt_write_line(pointer, length);
    if (capacity != 0) {
        rill_rt_release((uint8_t *)pointer, capacity, 1);
    }
}

static void print_list(const char *label, const void *list) {
    LINE(label);
    for (uint64_t index = 0;; index++) {
        const uint8_t *slot = rill_rt_list_w24_get(list, index);
        if (slot == NULL) {
            break;
        }
        rill_rt_write_line(*(const uint8_t **)slot, ((const size_t *)slot)[1]);
    }
}

void rill_startup(void) {
    if (mode_is("lists")) {
        void *inputs = rill_rt_inputs_capture();
        print_list("inputs", inputs);
        uint8_t error = 0;
        void *decoded = rill_rt_args_decode(inputs, &error);
        if (decoded == NULL) {
            LINE(error == 2 ? "invalid utf-8" : "other error");
        } else {
            print_list("decoded", decoded);
            LINE("dispose decoded");
            rill_rt_list_w24_dispose(decoded, drop_slot);
        }
        LINE("dispose inputs");
        rill_rt_list_w24_dispose(inputs, drop_slot);
    } else if (mode_is("write")) {
        LINE("hello world");
    } else if (mode_is("panic")) {
        LINE("before");
        const char *message = "something went wrong";
        rill_rt_panic((const uint8_t *)message, strlen(message));
    } else if (mode_is("args")) {
        for (size_t i = 0; i < rill_rt_arg_count(); i++) {
            size_t len;
            const uint8_t *arg = rill_rt_arg(i, &len);
            rill_rt_write_line(arg, len);
        }
    } else if (mode_is("env")) {
        for (size_t i = 0; i < rill_rt_env_count(); i++) {
            size_t len;
            const uint8_t *entry = rill_rt_env(i, &len);
            rill_rt_write_line(entry, len);
        }
#ifdef CHECKING
    } else if (mode_is("stack")) {
        describe_stack("startup");
        volatile uint8_t buffer[900 * 1024];
        for (size_t i = 0; i < sizeof buffer; i += 4096) {
            buffer[i] = 1;
        }
        uintptr_t low, high;
        rill_rt_entry_stack_region(&low, &high);
        uintptr_t first = (uintptr_t)&buffer[0];
        LINE(first >= low && first + sizeof buffer <= high ? "buffer inside" : "buffer outside");
        sink = buffer[0];
    } else if (mode_is("below")) {
        uintptr_t low, high;
        rill_rt_entry_stack_region(&low, &high);
        sink = *(volatile uint8_t *)low;
        LINE("lowest byte readable");
        sink = *(volatile uint8_t *)(low - 1);
        LINE("guard readable");
    } else if (mode_is("deep")) {
        uintptr_t low, high;
        rill_rt_entry_stack_region(&low, &high);
        sink = *(volatile uint8_t *)(low - 32768);
        LINE("deep guard readable");
#endif
    } else if (mode_is("leak")) {
        uint8_t *block = rill_rt_allocate(16, 8);
        block = rill_rt_grow(block, 16, 8, 4096);
        uint8_t *other = rill_rt_allocate(32, 8);
        rill_rt_release(other, 32, 8);
        block[0] = 1;
    } else if (mode_is("leak-panic")) {
        uint8_t *block = rill_rt_allocate(16, 8);
        block[0] = 1;
        const char *message = "holding an allocation";
        rill_rt_panic((const uint8_t *)message, strlen(message));
    } else if (mode_is("alloc")) {
        uint8_t *block = rill_rt_allocate(16, 8);
        memcpy(block, "0123456789abcdef", 16);
        block = rill_rt_grow(block, 16, 8, 4096);
        memset(block + 16, 'x', 4080);
        LINE(memcmp(block, "0123456789abcdef", 16) == 0 ? "kept" : "lost");
        rill_rt_release(block, 4096, 8);
        uint8_t *aligned = rill_rt_allocate(64, 64);
        LINE(((uintptr_t)aligned % 64) == 0 ? "aligned" : "misaligned");
        rill_rt_release(aligned, 64, 64);
    } else if (mode_is("outside")) {
        void *page = mmap(NULL, 4096, PROT_NONE, MAP_PRIVATE | MAP_ANON, -1, 0);
        sink = *(volatile uint8_t *)page;
        LINE("should not reach");
    } else if (mode_is("wait")) {
        LINE("ready");
        unsigned left = 600;
        while (left != 0) {
            left = sleep(left);
        }
    }
#ifdef CHECKING
    else if (mode_is("near-end")) {
        size_t len;
        const uint8_t *arg = rill_rt_arg(2, &len);
        uintptr_t low, high;
        rill_rt_entry_stack_region(&low, &high);
        char buf[32];
        memset(buf, 0, sizeof buf);
        memcpy(buf, arg, len < 31 ? len : 31);
        size_t distance = strtoul(buf, NULL, 10);
        recurse_near_end(low, distance);
    }
#endif
}

void rill_startup_cleanup(void) {
#ifdef CHECKING
    if (mode_is("stack")) {
        describe_stack("cleanup");
    }
#endif
    LINE("cleanup");
}
"#;

#[cfg(target_os = "macos")]
const NATIVE_LIBS: &[&str] = &["-liconv", "-lSystem", "-lc", "-lm"];
#[cfg(target_os = "linux")]
const NATIVE_LIBS: &[&str] = &[
    "-lgcc_s",
    "-lutil",
    "-lrt",
    "-lpthread",
    "-lm",
    "-ldl",
    "-lc",
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Archive {
    Product,
    Checking,
    Test,
    TestChecking,
}

fn static_library(archive_kind: Archive) -> PathBuf {
    built_library(archive_kind).unwrap_or_else(|message| panic!("{message}"))
}

fn built_library(archive_kind: Archive) -> Result<PathBuf, String> {
    static PRODUCT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    static CHECKING: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    static TEST: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    static TEST_CHECKING: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let cell = match archive_kind {
        Archive::Product => &PRODUCT,
        Archive::Checking => &CHECKING,
        Archive::Test => &TEST,
        Archive::TestChecking => &TEST_CHECKING,
    };
    cell.get_or_init(|| build_static_library(archive_kind))
        .clone()
}

fn build_static_library(archive_kind: Archive) -> Result<PathBuf, String> {
    let executable =
        std::env::current_exe().map_err(|error| format!("test executable path: {error}"))?;
    let profile_directory = executable
        .parent()
        .and_then(Path::parent)
        .ok_or("no profile directory above deps")?;
    let target_directory = profile_directory.parent().ok_or("no target directory")?;
    let profile = profile_directory
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("profile directory has no name")?;
    let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    build.args(["build", "--locked", "-p", "rill-runtime", "--target-dir"]);
    let mut archive = match archive_kind {
        Archive::Checking => {
            build.arg(target_directory.join("checking-runtime"));
            build.args(["--features", "checking"]);
            target_directory.join("checking-runtime")
        }
        Archive::Test => {
            build.arg(target_directory.join("test-runtime"));
            build.args(["--features", "test-entry"]);
            target_directory.join("test-runtime")
        }
        Archive::TestChecking => {
            build.arg(target_directory.join("test-checking-runtime"));
            build.args(["--features", "checking,test-entry"]);
            target_directory.join("test-checking-runtime")
        }
        Archive::Product => {
            build.arg(target_directory);
            target_directory.to_path_buf()
        }
    };
    build.current_dir(env!("CARGO_MANIFEST_DIR"));
    if profile != "debug" {
        build.args(["--profile", profile]);
    }
    let status = build
        .status()
        .map_err(|error| format!("cargo build of the runtime did not start: {error}"))?;
    if !status.success() {
        return Err("cargo build of the runtime failed".to_string());
    }
    archive.push(profile);
    archive.push("librill_runtime.a");
    if !archive.exists() {
        return Err(format!("{} was not built", archive.display()));
    }
    Ok(archive)
}

fn build_executable(name: &str, checking: bool, stack_size: Option<u64>) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("harness");
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join(format!("{name}.c"));
    fs::write(&source, STARTUP).unwrap();
    let program = directory.join(name);
    let mut command = Command::new("cc");
    command.args(checking.then_some("-DCHECKING"));
    if let Some(size) = stack_size {
        command.arg(format!("-DRILL_STACK_SIZE_BYTES={size}"));
    }
    let output = command
        .arg("-o")
        .arg(&program)
        .arg(&source)
        .arg(static_library(if checking {
            Archive::Checking
        } else {
            Archive::Product
        }))
        .args(NATIVE_LIBS)
        .output()
        .expect("host cc");
    assert!(
        output.status.success(),
        "cc failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    program
}

fn executable() -> &'static Path {
    static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
    EXECUTABLE.get_or_init(|| build_executable("startup", false, None))
}

fn checking_executable() -> &'static Path {
    static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
    EXECUTABLE.get_or_init(|| build_executable("checking", true, None))
}

fn run(arguments: Vec<OsString>) -> Output {
    Command::new(executable())
        .args(arguments)
        .env_clear()
        .output()
        .unwrap()
}

fn run_checking(arguments: Vec<OsString>) -> Output {
    Command::new(checking_executable())
        .args(arguments)
        .env_clear()
        .output()
        .unwrap()
}

fn mode(name: &str) -> Vec<OsString> {
    vec![name.into()]
}

#[test]
fn a_line_is_written_and_the_status_is_zero() {
    let output = run(mode("write"));
    assert_eq!(output.stdout, b"hello world\ncleanup\n");
    assert_eq!(output.stderr, b"");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_panic_writes_its_message_and_exits_101_without_cleanup() {
    let output = run(mode("panic"));
    assert_eq!(output.stdout, b"before\n");
    assert_eq!(output.stderr, b"panic: something went wrong\n");
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn a_closed_standard_output_is_a_panic_with_status_101() {
    let output = Command::new("sh")
        .args(["-c", r#"exec "$0" "$@" >&-"#])
        .arg(executable())
        .arg("write")
        .env_clear()
        .output()
        .unwrap();
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"panic: standard output is not writable\n");
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn a_standard_output_pipe_with_no_reader_is_a_panic_with_status_101() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(executable())
        .arg("write")
        .env_clear()
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"panic: standard output is not writable\n");
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn arguments_reach_startup_byte_for_byte() {
    let non_utf8 = OsString::from_vec(vec![b'a', 0xff, 0xfe, b'z']);
    let output = run(vec!["args".into(), non_utf8, "".into(), "two words".into()]);
    let mut expected = executable().as_os_str().as_encoded_bytes().to_vec();
    expected.extend_from_slice(b"\nargs\na\xff\xfez\n\ntwo words\ncleanup\n");
    assert_eq!(output.stdout, expected);
    assert_eq!(output.stderr, b"");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn environment_reaches_startup_byte_for_byte() {
    let output = Command::new(executable())
        .arg("env")
        .env_clear()
        .env("RILL_FIRST", "one")
        .env("RILL_SECOND", OsString::from_vec(vec![0xff, b'=', b'x']))
        .output()
        .unwrap();
    let mut lines: Vec<&[u8]> = output.stdout.split(|byte| *byte == b'\n').collect();
    lines.sort();
    assert_eq!(
        lines,
        [
            &b""[..],
            b"RILL_FIRST=one",
            b"RILL_SECOND=\xff=x",
            b"cleanup"
        ]
    );
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn allocator_functions_allocate_grow_and_release() {
    let output = run(mode("alloc"));
    assert_eq!(output.stdout, b"kept\naligned\ncleanup\n");
    assert_eq!(output.stderr, b"");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn startup_and_cleanup_run_inside_a_one_mebibyte_region() {
    let output = run_checking(mode("stack"));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "startup inside 1048576\nbuffer inside\ncleanup inside 1048576\ncleanup\n"
    );
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn the_runtime_reserves_the_stack_size_constant_rounded_up_to_a_page() {
    let requested: u64 = 2 * 1024 * 1024 + 1;
    // SAFETY: `sysconf` only reads a system constant.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    assert!(
        page.is_power_of_two(),
        "a power-of-two page size, got {page}"
    );
    let expected = requested.div_ceil(page as u64) * page as u64;
    let program = build_executable("checking-sized", true, Some(requested));
    let output = Command::new(&program)
        .arg("stack")
        .env_clear()
        .output()
        .unwrap();
    let expected_out =
        format!("startup inside {expected}\nbuffer inside\ncleanup inside {expected}\ncleanup\n");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        expected_out,
        "{output:?}"
    );
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn every_archive_references_the_stack_size_constant_and_none_defines_it() {
    for archive in [
        Archive::Product,
        Archive::Checking,
        Archive::Test,
        Archive::TestChecking,
    ] {
        let path = static_library(archive);
        assert!(
            undefined_symbols(&path).contains("rill_stack_size"),
            "the {archive:?} archive references no rill_stack_size"
        );
        assert!(
            !defined_symbols(&path).contains("rill_stack_size"),
            "the {archive:?} archive defines rill_stack_size"
        );
    }
}

#[test]
fn the_byte_below_the_region_cannot_be_read() {
    let output = run_checking(mode("below"));
    assert_eq!(output.stdout, b"lowest byte readable\n");
    let signal = output.status.signal();
    assert_eq!(signal, Some(libc::SIGABRT), "{:?}", output.status);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected_line = "fatal: stack overflow: the program's stack is 1048576 bytes\n";
    assert_eq!(stderr, expected_line, "expected exact overflow line");
}

#[test]
fn a_fault_deep_inside_the_guard_reports_the_overflow() {
    let output = run_checking(mode("deep"));
    assert_eq!(output.stdout, b"");
    let signal = output.status.signal();
    assert_eq!(signal, Some(libc::SIGABRT), "{:?}", output.status);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected_line = "fatal: stack overflow: the program's stack is 1048576 bytes\n";
    assert_eq!(stderr, expected_line, "expected exact overflow line");
}

#[test]
fn a_stack_size_no_machine_can_reserve_is_a_panic_with_status_101() {
    let program = build_executable("unreservable", false, Some(1u64 << 62));
    let output = Command::new(&program).env_clear().output().unwrap();
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"panic: cannot reserve the entry stack\n");
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn the_product_archive_reports_nothing_even_with_a_live_allocation() {
    let output = run(mode("leak"));
    assert_eq!(output.stdout, b"cleanup\n");
    assert_eq!(output.stderr, b"");
    assert_eq!(output.status.code(), Some(0));
    let output = run(mode("leak-panic"));
    assert_eq!(output.stderr, b"panic: holding an allocation\n");
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn the_checking_allocator_reports_zero_after_every_block_is_released() {
    for arguments in [mode("write"), mode("alloc"), mode("stack")] {
        let output = run_checking(arguments);
        assert_eq!(output.stderr, b"live allocations: 0\n");
        assert_eq!(output.status.code(), Some(0));
    }
}

#[test]
fn the_checking_allocator_counts_a_grown_block_once() {
    let output = run_checking(mode("leak"));
    assert_eq!(output.stdout, b"cleanup\n");
    assert_eq!(output.stderr, b"live allocations: 1\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn the_checking_allocator_reports_after_the_panic_line() {
    let output = run_checking(mode("leak-panic"));
    assert_eq!(
        output.stderr,
        b"panic: holding an allocation\nlive allocations: 1\n"
    );
    assert_eq!(output.stdout, b"");
    assert_eq!(output.status.code(), Some(101));
    let output = run_checking(mode("panic"));
    assert_eq!(
        output.stderr,
        b"panic: something went wrong\nlive allocations: 0\n"
    );
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn the_argument_list_is_captured_decoded_read_and_disposed_last_to_first() {
    let output = run_checking(vec!["lists".into(), "b".into(), "c".into()]);
    let program = checking_executable().display().to_string();
    let expected = format!(
        "inputs\n{program}\nlists\nb\nc\ndecoded\n{program}\nlists\nb\nc\n\
         dispose decoded\nc\nb\nlists\n{program}\ndispose inputs\nc\nb\nlists\n{program}\ncleanup\n"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn an_argument_that_is_not_utf8_gives_a_null_list_and_the_invalid_utf8_index() {
    use std::os::unix::ffi::OsStringExt;
    let output = run_checking(vec!["lists".into(), OsString::from_vec(vec![0x66, 0xff])]);
    let program = checking_executable().display().to_string();
    let mut expected = format!("inputs\n{program}\nlists\n").into_bytes();
    expected.extend_from_slice(b"f\xff\ninvalid utf-8\ndispose inputs\nf\xff\nlists\n");
    expected.extend_from_slice(format!("{program}\ncleanup\n").as_bytes());
    assert_eq!(output.stdout, expected);
    assert_eq!(output.stderr, b"live allocations: 0\n");
    assert_eq!(output.status.code(), Some(0));
}

fn defined_symbols(archive: &Path) -> String {
    let mut nm = Command::new("nm");
    nm.arg("-g");
    nm.arg(if cfg!(target_os = "macos") {
        "-U"
    } else {
        "--defined-only"
    });
    String::from_utf8_lossy(&nm.arg(archive).output().expect("nm").stdout).into_owned()
}

#[test]
fn the_product_archive_exports_no_counting_allocator_and_no_test_support_symbol() {
    let product = defined_symbols(&static_library(Archive::Product));
    let checking = defined_symbols(&static_library(Archive::Checking));
    for name in ["rill_rt_entry_stack_region", "counting"] {
        assert!(
            checking.contains(name),
            "the checking archive lists no {name}"
        );
        assert!(
            !product.contains(name),
            "the product archive lists {name}:\n{product}"
        );
    }
    for name in ["rill_rt_allocate", "rill_rt_write_line", "main"] {
        assert!(
            product.contains(name),
            "the product archive lists no {name}"
        );
    }
}

fn undefined_symbols(archive: &Path) -> String {
    let output = Command::new("nm")
        .args(["-u"])
        .arg(archive)
        .output()
        .expect("nm");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn only_the_test_archives_reference_the_test_symbols_and_never_the_startup_symbols() {
    for archive in [Archive::Test, Archive::TestChecking] {
        let undefined = undefined_symbols(&static_library(archive));
        for name in ["rill_test_count", "rill_tests"] {
            assert!(
                undefined.contains(name),
                "the {archive:?} archive references no {name}"
            );
        }
        for name in ["rill_startup", "rill_startup_cleanup"] {
            assert!(
                !undefined.contains(name),
                "the {archive:?} archive references {name}:\n{undefined}"
            );
        }
        let defined = defined_symbols(&static_library(archive));
        for name in [
            "main",
            "rill_rt_allocate",
            "rill_rt_write_line",
            "rill_rt_panic",
        ] {
            assert!(
                defined.contains(name),
                "the {archive:?} archive defines no {name}"
            );
        }
        for name in ["rill_test_count", "rill_tests", "rill_startup"] {
            assert!(
                !defined.contains(name),
                "the {archive:?} archive defines {name}"
            );
        }
    }
    for archive in [Archive::Product, Archive::Checking] {
        let undefined = undefined_symbols(&static_library(archive));
        for name in ["rill_test_count", "rill_tests"] {
            assert!(
                !undefined.contains(name),
                "a product or checking archive references {name}"
            );
        }
        for name in ["rill_startup", "rill_startup_cleanup"] {
            assert!(
                undefined.contains(name),
                "the {archive:?} archive references no {name}"
            );
        }
    }
}

const EXPECTATIONS: &str = r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifndef RILL_STACK_SIZE_BYTES
#define RILL_STACK_SIZE_BYTES (1024 * 1024)
#endif

const uint64_t rill_stack_size = RILL_STACK_SIZE_BYTES;

size_t rill_rt_arg_count(void);
size_t rill_rt_env_count(void);
_Noreturn void rill_rt_panic(const uint8_t *ptr, size_t len);
void rill_rt_test_operand_i32(uint32_t side, int32_t value);
uint8_t *rill_rt_allocate(size_t size, size_t align);
void rill_rt_release(uint8_t *ptr, size_t size, size_t align);

void rill_startup(void) {
    static const char text[] = "startup called\n";
    write(2, text, sizeof text - 1);
    abort();
}

void rill_startup_cleanup(void) {
    static const char text[] = "startup cleanup called\n";
    write(2, text, sizeof text - 1);
    abort();
}

static void channel(const char *text) {
    write(3, text, strlen(text));
}

static volatile uint8_t sink;

#define TOUCH_DOWNWARDS(name, size) \
    __attribute__((noinline)) static void name(void) { \
        volatile uint8_t buffer[size]; \
        for (size_t i = size; i >= 4096; i -= 4096) { \
            buffer[i - 1] = 1; \
        } \
        sink = buffer[size - 1]; \
    }

TOUCH_DOWNWARDS(touch_900_kibibytes, 900 * 1024)
TOUCH_DOWNWARDS(touch_2_mebibytes, 2 * 1024 * 1024)

#if defined(ORDERED)
static bool first(void) { channel("ran 0\n"); return true; }
static bool second(void) { channel("ran 1\n"); return false; }
static bool third(void) { channel("ran 2\n"); return true; }
const uint64_t rill_test_count = 3;
bool (*const rill_tests[])(void) = { first, second, third };
#elif defined(OPERANDS)
static bool failed_with_the_extremes(void) {
    rill_rt_test_operand_i32(0, INT32_MIN);
    rill_rt_test_operand_i32(1, INT32_MAX);
    return false;
}
static bool passed_with_operands(void) {
    rill_rt_test_operand_i32(0, 4);
    rill_rt_test_operand_i32(1, 4);
    return true;
}
static bool failed_without_operands(void) { return false; }
static bool failed_with_zero(void) {
    rill_rt_test_operand_i32(0, 0);
    rill_rt_test_operand_i32(1, -1);
    return false;
}
const uint64_t rill_test_count = 4;
bool (*const rill_tests[])(void) = {
    failed_with_the_extremes, passed_with_operands, failed_without_operands, failed_with_zero
};
#elif defined(EMPTY)
const uint64_t rill_test_count = 0;
bool (*const rill_tests[])(void) = { NULL };
#elif defined(CAPTURES)
static bool nothing_captured(void) {
    return rill_rt_arg_count() == 0 && rill_rt_env_count() == 0;
}
const uint64_t rill_test_count = 1;
bool (*const rill_tests[])(void) = { nothing_captured };
#elif defined(ALLOCATIONS)
static void hold(size_t count) {
    for (size_t i = 0; i < count; i++) {
        uint8_t *block = rill_rt_allocate(16, 8);
        block[0] = 1;
    }
}
static bool two(void) { hold(2); return true; }
static bool zero(void) {
    uint8_t *block = rill_rt_allocate(16, 8);
    rill_rt_release(block, 16, 8);
    return false;
}
static bool one(void) { hold(1); return true; }
const uint64_t rill_test_count = 3;
bool (*const rill_tests[])(void) = { two, zero, one };
#elif defined(CHECKING_PANICS)
static bool panics(void) {
    uint8_t *block = rill_rt_allocate(16, 8);
    block[0] = 1;
    const char *message = "boom";
    rill_rt_panic((const uint8_t *)message, strlen(message));
}
const uint64_t rill_test_count = 1;
bool (*const rill_tests[])(void) = { panics };
#elif defined(CHECKING_UNWRITABLE)
static bool panics(void) {
    uint8_t *block = rill_rt_allocate(16, 8);
    block[0] = 1;
    close(3);
    const char *message = "boom";
    rill_rt_panic((const uint8_t *)message, strlen(message));
}
const uint64_t rill_test_count = 1;
bool (*const rill_tests[])(void) = { panics };
#elif defined(PANICS)
static bool fine(void) { return true; }
static bool panics(void) {
    const char *message = "boom";
    rill_rt_panic((const uint8_t *)message, strlen(message));
}
static bool never(void) { channel("ran 2\n"); return true; }
const uint64_t rill_test_count = 3;
bool (*const rill_tests[])(void) = { fine, panics, never };
#elif defined(WIDE_STACK)
static bool inside_the_entry_stack(void) { touch_900_kibibytes(); return true; }
const uint64_t rill_test_count = 1;
bool (*const rill_tests[])(void) = { inside_the_entry_stack };
#elif defined(OVERRUN)
static bool past_the_entry_stack(void) { touch_2_mebibytes(); return true; }
const uint64_t rill_test_count = 1;
bool (*const rill_tests[])(void) = { past_the_entry_stack };
#endif
"#;

fn test_executable(scenario: &str) -> PathBuf {
    static BUILT: Mutex<BTreeMap<String, Result<PathBuf, String>>> = Mutex::new(BTreeMap::new());
    let built = {
        let mut built = BUILT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        built
            .entry(scenario.to_string())
            .or_insert_with(|| build_test_executable(scenario))
            .clone()
    };
    built.unwrap_or_else(|message| panic!("{message}"))
}

fn build_test_executable(scenario: &str) -> Result<PathBuf, String> {
    let archive = if scenario == "ALLOCATIONS" || scenario.starts_with("CHECKING_") {
        built_library(Archive::TestChecking)?
    } else {
        built_library(Archive::Test)?
    };
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("harness-test-entry");
    fs::create_dir_all(&directory).map_err(|error| format!("harness directory: {error}"))?;
    let source = directory.join("expectations.c");
    fs::write(&source, EXPECTATIONS).map_err(|error| format!("expectations source: {error}"))?;
    let program = directory.join(scenario.to_lowercase());
    let output = Command::new("cc")
        .arg(format!("-D{scenario}"))
        .arg("-o")
        .arg(&program)
        .arg(&source)
        .arg(archive)
        .args(NATIVE_LIBS)
        .output()
        .map_err(|error| format!("host cc: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cc failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(program)
}

struct TestRun {
    records: Vec<u8>,
    output: Output,
}

fn run_with_results(program: &Path, configure: impl FnOnce(&mut Command)) -> TestRun {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let (mut reader, writer) = std::io::pipe().unwrap();
    let descriptor = writer.as_raw_fd();
    let mut command = Command::new(program);
    command.env_clear();
    configure(&mut command);
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    // SAFETY: the closure calls only `dup2` and `fcntl`, which are async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            if descriptor == 3 {
                libc::fcntl(3, libc::F_SETFD, 0);
            } else if libc::dup2(descriptor, 3) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().unwrap();
    drop(command);
    drop(writer);
    let mut records = Vec::new();
    reader.read_to_end(&mut records).unwrap();
    TestRun {
        records,
        output: child.wait_with_output().unwrap(),
    }
}

fn assert_silent(run: &TestRun) {
    assert_eq!(run.output.stdout, b"");
    assert_eq!(run.output.stderr, b"");
}

#[test]
fn each_expectation_runs_once_in_order_and_a_record_follows_it() {
    let run = run_with_results(&test_executable("ORDERED"), |_| {});
    assert_eq!(
        String::from_utf8_lossy(&run.records),
        "rill-test 1\nran 0\nresult 0 pass\nran 1\nresult 1 fail\nran 2\nresult 2 pass\nsummary 3\n"
    );
    assert_silent(&run);
    assert_eq!(run.output.status.code(), Some(0));
}

#[test]
fn checked_test_entry_counts_each_expectation_from_zero() {
    let run = run_with_results(&test_executable("ALLOCATIONS"), |_| {});
    assert_eq!(
        String::from_utf8_lossy(&run.records),
        "rill-test 1\nlive 0 2\nresult 0 pass\nlive 1 0\nresult 1 fail\nlive 2 1\nresult 2 pass\nsummary 3\n"
    );
    assert_silent(&run);
    assert_eq!(run.output.status.code(), Some(0));
}

#[test]
fn only_a_failed_expectation_sends_the_operands_it_reported_and_the_next_starts_clean() {
    let run = run_with_results(&test_executable("OPERANDS"), |_| {});
    assert_eq!(
        String::from_utf8_lossy(&run.records),
        "rill-test 1\nresult 0 fail left i32 -2147483648 right i32 2147483647\nresult 1 pass\nresult 2 fail\nresult 3 fail left i32 0 right i32 -1\nsummary 4\n"
    );
    assert_silent(&run);
    assert_eq!(run.output.status.code(), Some(0));
}

#[test]
fn only_the_test_archives_define_the_operand_report() {
    let name = "rill_rt_test_operand_i32";
    for archive in [Archive::Test, Archive::TestChecking] {
        assert!(defined_symbols(&static_library(archive)).contains(name));
    }
    for archive in [Archive::Product, Archive::Checking] {
        assert!(!defined_symbols(&static_library(archive)).contains(name));
    }
}

#[test]
fn no_expectation_gives_the_header_and_a_summary_of_zero() {
    let run = run_with_results(&test_executable("EMPTY"), |_| {});
    assert_eq!(run.records, b"rill-test 1\nsummary 0\n");
    assert_silent(&run);
    assert_eq!(run.output.status.code(), Some(0));
}

#[test]
fn arguments_and_environment_are_not_captured() {
    let run = run_with_results(&test_executable("CAPTURES"), |command| {
        command.args(["one", "two words"]).env("RILL_FIRST", "one");
    });
    assert_eq!(run.records, b"rill-test 1\nresult 0 pass\nsummary 1\n");
    assert_silent(&run);
    assert_eq!(run.output.status.code(), Some(0));
}

#[test]
fn checked_test_entry_reports_live_after_a_panic_without_a_result() {
    let run = run_with_results(&test_executable("CHECKING_PANICS"), |_| {});
    assert_eq!(run.records, b"rill-test 1\nlive 0 1\n");
    assert_eq!(run.output.stdout, b"");
    assert_eq!(run.output.stderr, b"panic: boom\n");
    assert_eq!(run.output.status.code(), Some(101));
}

#[test]
fn checked_panic_with_an_unwritable_channel_does_not_panic_again() {
    let run = run_with_results(&test_executable("CHECKING_UNWRITABLE"), |_| {});
    assert_eq!(run.records, b"rill-test 1\n");
    assert_eq!(run.output.stdout, b"");
    assert_eq!(run.output.stderr, b"panic: boom\n");
    assert_eq!(run.output.status.code(), Some(101));
}

#[test]
fn a_panic_keeps_the_earlier_records_and_sends_no_summary() {
    let run = run_with_results(&test_executable("PANICS"), |_| {});
    assert_eq!(run.records, b"rill-test 1\nresult 0 pass\n");
    assert_eq!(run.output.stdout, b"");
    assert_eq!(run.output.stderr, b"panic: boom\n");
    assert_eq!(run.output.status.code(), Some(101));
}

#[test]
fn startup_is_never_called() {
    for scenario in ["ORDERED", "EMPTY", "PANICS"] {
        let run = run_with_results(&test_executable(scenario), |_| {});
        assert!(
            !String::from_utf8_lossy(&run.output.stderr).contains("startup"),
            "{scenario}: {:?}",
            run.output
        );
        assert_ne!(run.output.status.signal(), Some(libc::SIGABRT));
    }
}

#[test]
fn expectations_run_on_the_one_mebibyte_entry_stack() {
    let run = run_with_results(&test_executable("WIDE_STACK"), |_| {});
    assert_eq!(run.records, b"rill-test 1\nresult 0 pass\nsummary 1\n");
    assert_eq!(run.output.status.code(), Some(0));
    let run = run_with_results(&test_executable("OVERRUN"), |_| {});
    assert_eq!(run.records, b"rill-test 1\n");
    let signal = run.output.status.signal();
    assert_eq!(signal, Some(libc::SIGABRT), "{:?}", run.output.status);
    let stderr = String::from_utf8_lossy(&run.output.stderr);
    let expected_line = "fatal: stack overflow: the program's stack is 1048576 bytes\n";
    assert_eq!(stderr, expected_line, "expected exact overflow line");
}

#[test]
fn a_result_channel_that_is_not_open_is_a_panic_with_status_101() {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(test_executable("ORDERED"));
    command.env_clear();
    // SAFETY: the closure calls only `close`, which is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            libc::close(3);
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert_eq!(output.stdout, b"");
    assert_eq!(
        output.stderr,
        b"panic: test result channel is not writable\n"
    );
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn a_result_channel_with_no_reader_is_a_panic_with_status_101() {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let descriptor = writer.as_raw_fd();
    let mut command = Command::new(test_executable("ORDERED"));
    command.env_clear();
    // SAFETY: the closure calls only `dup2` and `fcntl`, which are async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            if descriptor == 3 {
                libc::fcntl(3, libc::F_SETFD, 0);
            } else if libc::dup2(descriptor, 3) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert_eq!(output.stdout, b"");
    assert_eq!(
        output.stderr,
        b"panic: test result channel is not writable\n"
    );
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn the_outside_mode_faults_on_a_prot_none_page() {
    let output = run(mode("outside"));
    assert!(output.status.signal().is_some());
    let signal = output.status.signal().unwrap();
    assert!(signal == libc::SIGSEGV || signal == libc::SIGBUS);
    assert_eq!(output.stderr, b"");
}

#[test]
fn the_near_end_mode_sweeps_distances_and_either_completes_or_overflows() {
    let mut saw_success = false;
    let mut saw_overflow = false;

    for distance in (256..=8192).step_by(256) {
        let output = run_checking(vec!["near-end".into(), distance.to_string().into()]);

        if output.status.code() == Some(0) {
            assert_eq!(output.stdout, b"near the end\ncleanup\n");
            assert_eq!(output.stderr, b"live allocations: 0\n");
            saw_success = true;
        } else if output.status.signal() == Some(libc::SIGABRT) {
            let expected = format!(
                "fatal: stack overflow: the program's stack is {} bytes\n",
                1048576
            );
            assert_eq!(output.stderr, expected.as_bytes());
            saw_overflow = true;
        } else {
            panic!(
                "unexpected outcome at distance {}: {:?}",
                distance, output.status
            );
        }
    }

    assert!(saw_success, "never saw a successful run");
    assert!(saw_overflow, "never saw an overflow");
}

struct Reaped(Option<std::process::Child>);

impl Drop for Reaped {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn signal_ends_the_child(child: &mut std::process::Child, signal: i32) -> std::process::ExitStatus {
    use std::time::{Duration, Instant};

    // SAFETY: the pid names this test's own child process.
    let sent = unsafe { libc::kill(child.id() as i32, signal) };
    assert_eq!(sent, 0, "killing with signal {signal} failed");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait().expect("try_wait on the program") {
            return status;
        }
        if Instant::now() >= deadline {
            panic!("signal {signal} did not end the program");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_wait_mode_keeps_its_signal_when_killed() {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;

    for signal in [libc::SIGSEGV, libc::SIGBUS] {
        let mut command = Command::new(checking_executable());
        command
            .args(mode("wait"))
            .env_clear()
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let stdout = child.stdout.take().expect("piped standard output");
        let mut stderr = child.stderr.take().expect("piped standard error");
        let mut holder = Reaped(Some(child));
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read the ready line");
        assert_eq!(line, "ready\n");
        let status = signal_ends_the_child(
            holder.0.as_mut().expect("the program is still alive"),
            signal,
        );
        assert_eq!(status.signal(), Some(signal));
        let mut report = String::new();
        stderr
            .read_to_string(&mut report)
            .expect("read the program's standard error");
        assert!(report.is_empty(), "{report}");
    }
}
