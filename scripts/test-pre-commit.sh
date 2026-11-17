#!/bin/bash
# Exercise the final coverage-ledger pre-commit hook through real commits in throwaway repos.
set -eu
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX

repo_root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
hook_path="$repo_root/.githooks/pre-commit"
ledger_checker="$repo_root/scripts/check-ledger"
tmp_root=$(mktemp -d "${TMPDIR:-/tmp}/spool-migration-hook-tests.XXXXXX")
trap 'rm -rf "$tmp_root"' EXIT HUP INT TERM
passes=0

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

pass() {
    passes=$((passes + 1))
    echo "PASS: $*"
}

new_repo() {
    name=$1
    repo="$tmp_root/$name"
    mkdir -p "$repo/Tests" "$repo/.scratch/rust-core-rewrite" "$repo/scripts"
    git -C "$repo" init -q
    git -C "$repo" config user.name "Hook Test"
    git -C "$repo" config user.email "hook-test@example.invalid"
    git -C "$repo" config commit.gpgsign false
    cp "$ledger_checker" "$repo/scripts/check-ledger"
    cat > "$repo/.scratch/rust-core-rewrite/test-ledger.toml" <<'LEDGER'
schema_version = 1
phase = "migration"
baseline_swift_tests = 1
baseline_swift_suites = 1

[[suite]]
id = "sample"
legacy_paths = ["Tests/SampleTests.swift"]
legacy_declaration_count = 1
contracts = ["sample.contract"]
owner = "pending"
disposition = "pending"
replacement = []
evidence = []
coverage_retained = false
LEDGER
    printf '%s\n' "$repo"
}

install_hook() {
    repo=$1
    mkdir -p "$repo/.githooks"
    cp "$hook_path" "$repo/.githooks/pre-commit"
    mkdir -p "$repo/.git/hooks"
    cp "$hook_path" "$repo/.git/hooks/pre-commit"
    chmod +x "$repo/.git/hooks/pre-commit"
}

write_one_test() {
    repo=$1
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}

    func testLegacyNameIsNotADeclaration() {}
}
SWIFT
}

write_two_tests() {
    repo=$1
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}

    @Test("replaced")
    func replaced() {}
}
SWIFT
}

commit_baseline() {
    repo=$1
    git -C "$repo" add .
    git -C "$repo" commit -q -m baseline
}

assert_commit_succeeds() {
    repo=$1
    shift
    output=$(git -C "$repo" commit -m verified-change 2>&1) || {
        printf '%s\n' "$output" >&2
        fail "expected commit to succeed"
    }
    for expected do
        case "$output" in
            *"$expected"*) ;;
            *)
                printf '%s\n' "$output" >&2
                fail "commit output did not contain: $expected"
                ;;
        esac
    done
}

assert_commit_fails() {
    repo=$1
    shift
    if output=$(git -C "$repo" commit -m unverified-change 2>&1); then
        printf '%s\n' "$output" >&2
        fail "expected commit to be rejected"
    fi
    for expected do
        case "$output" in
            *"$expected"*) ;;
            *)
                printf '%s\n' "$output" >&2
                fail "rejected commit output did not contain: $expected"
                ;;
        esac
    done
}

test_counts_test_declarations_only() {
    repo=$(new_repo counts-only)
    write_one_test "$repo"
    commit_baseline "$repo"
    install_hook "$repo"
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}
}
SWIFT
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_succeeds "$repo" "@Test declarations: 1 -> 1"
    pass "counts @Test declarations without double-counting legacy names"
}



test_worktree_rust_test_rename_without_ledger_is_rejected() {
    repo=$(new_repo worktree-rust-test-rename)
    mkdir -p "$repo/crates/sample/src"
    cat > "$repo/crates/sample/src/lib.rs" <<'RUST'
#[test]
fn rust_contract() {}
RUST
    commit_baseline "$repo"
    cat > "$repo/crates/sample/src/lib.rs" <<'RUST'
#[test]
fn rust_contract_renamed() {}
RUST
    if output=$(cd "$repo" && ./scripts/check-ledger --worktree 2>&1); then
        printf '%s
' "$output" >&2
        fail "expected worktree Rust test rename to be rejected"
    fi
    case "$output" in
        *"Rust tests removed or renamed"*) ;;
        *)
            printf '%s
' "$output" >&2
            fail "worktree rejection did not identify the Rust test rename"
            ;;
    esac
    pass "rejects worktree Rust test renames without a ledger update"
}


test_rust_test_removal_without_ledger_is_rejected() {
    repo=$(new_repo rust-test-removal)
    mkdir -p "$repo/crates/sample/src"
    cat > "$repo/crates/sample/src/lib.rs" <<'RUST'
#[test]
fn rust_contract() {}
RUST
    commit_baseline "$repo"
    install_hook "$repo"
    printf '%s
' 'pub fn sample() {}' > "$repo/crates/sample/src/lib.rs"
    git -C "$repo" add crates/sample/src/lib.rs
    assert_commit_fails "$repo" "Rust tests removed or renamed" "ledger was not updated"
    pass "rejects Rust test removal without a ledger update"
}


test_rust_test_removal_with_recorded_evidence_is_allowed() {
    repo=$(new_repo rust-test-removal-recorded)
    mkdir -p "$repo/crates/sample/src"
    cat > "$repo/crates/sample/src/lib.rs" <<'RUST'
#[test]
fn rust_contract() {}
RUST
    commit_baseline "$repo"
    install_hook "$repo"
    printf '%s
' 'pub fn sample() {}' > "$repo/crates/sample/src/lib.rs"
    cat > "$repo/.scratch/rust-core-rewrite/test-ledger.toml" <<'LEDGER'
schema_version = 1
phase = "migration"
baseline_swift_tests = 1
baseline_swift_suites = 1

[[suite]]
id = "sample"
legacy_paths = ["Tests/SampleTests.swift"]
legacy_declaration_count = 1
contracts = ["sample.contract"]
owner = "spool-domain"
disposition = "R"
replacement = ["rust:crates/sample/src/lib.rs::rust_contract"]
evidence = ["cargo test -p sample"]
coverage_retained = true
LEDGER
    git -C "$repo" add -A
    assert_commit_succeeds "$repo" "migration ledger updated with replacement evidence"
    pass "allows Rust test removal when the old identity and evidence are recorded"
}

test_equal_count_test_replacement_is_rejected() {
    repo=$(new_repo equal-count-replacement)
    write_one_test "$repo"
    commit_baseline "$repo"
    install_hook "$repo"
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("renamed")
    func renamed() {}
}
SWIFT
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_fails "$repo" "@Test declarations: 1 -> 1" "tests removed or renamed"
    pass "rejects equal-count test identity replacement without a ledger update"
}

test_decrease_without_ledger_is_rejected() {
    repo=$(new_repo decrease-without-ledger)
    write_two_tests "$repo"
    sed -i.bak -e 's/baseline_swift_tests = 1/baseline_swift_tests = 2/' -e 's/legacy_declaration_count = 1/legacy_declaration_count = 2/' "$repo/.scratch/rust-core-rewrite/test-ledger.toml"
    rm -f "$repo/.scratch/rust-core-rewrite/test-ledger.toml.bak"
    commit_baseline "$repo"
    install_hook "$repo"
    write_one_test "$repo"
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_fails "$repo" "@Test declarations: 2 -> 1" "ledger was not updated"
    pass "rejects a declaration decrease when the ledger is unchanged"
}


test_empty_replacement_evidence_is_rejected() {
    repo=$(new_repo empty-replacement-evidence)
    write_two_tests "$repo"
    sed -i.bak -e 's/baseline_swift_tests = 1/baseline_swift_tests = 2/' -e 's/legacy_declaration_count = 1/legacy_declaration_count = 2/' "$repo/.scratch/rust-core-rewrite/test-ledger.toml"
    rm -f "$repo/.scratch/rust-core-rewrite/test-ledger.toml.bak"
    commit_baseline "$repo"
    install_hook "$repo"
    write_one_test "$repo"
    sed -i.bak 's/disposition = "pending"/disposition = "R"/' "$repo/.scratch/rust-core-rewrite/test-ledger.toml"
    rm -f "$repo/.scratch/rust-core-rewrite/test-ledger.toml.bak"
    git -C "$repo" add Tests/SampleTests.swift .scratch/rust-core-rewrite/test-ledger.toml
    assert_commit_fails "$repo" "replacement evidence is incomplete" "sample"
    pass "rejects a reduction whose ledger lacks replacement evidence"
}

test_decrease_with_updated_ledger_is_allowed() {
    repo=$(new_repo decrease-with-ledger)
    write_two_tests "$repo"
    sed -i.bak -e 's/baseline_swift_tests = 1/baseline_swift_tests = 2/' -e 's/legacy_declaration_count = 1/legacy_declaration_count = 2/' "$repo/.scratch/rust-core-rewrite/test-ledger.toml"
    rm -f "$repo/.scratch/rust-core-rewrite/test-ledger.toml.bak"
    commit_baseline "$repo"
    install_hook "$repo"
    write_one_test "$repo"
    cat > "$repo/.scratch/rust-core-rewrite/test-ledger.toml" <<'LEDGER'
schema_version = 1
phase = "migration"
baseline_swift_tests = 2
baseline_swift_suites = 1

[[suite]]
id = "sample"
legacy_paths = ["Tests/SampleTests.swift"]
legacy_declaration_count = 2
contracts = ["sample.contract"]
owner = "spool-domain"
disposition = "R"
replacement = ["rust: sample.contract"]
evidence = ["cargo test -p spool-domain sample_contract"]
coverage_retained = true
LEDGER
    git -C "$repo" add Tests/SampleTests.swift .scratch/rust-core-rewrite/test-ledger.toml
    assert_commit_succeeds "$repo" "@Test declarations: 2 -> 1" "ledger updated"
    pass "allows a declaration decrease with replacement evidence"
}


test_suite_identity_rename_is_rejected() {
    repo=$(new_repo suite-identity-rename)
    write_one_test "$repo"
    commit_baseline "$repo"
    install_hook "$repo"
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite("Renamed suite") struct SampleTests {
    @Test("kept")
    func kept() {}
}
SWIFT
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_fails "$repo" "suites removed or renamed" "ledger was not updated"
    pass "rejects a suite identity rename without a ledger update"
}

test_rename_without_ledger_is_rejected() {
    repo=$(new_repo renamed-without-ledger)
    write_one_test "$repo"
    commit_baseline "$repo"
    install_hook "$repo"
    git -C "$repo" mv Tests/SampleTests.swift Tests/RenamedTests.swift
    git -C "$repo" add -A
    assert_commit_fails "$repo" "test file deleted or renamed" "ledger was not updated"
    pass "rejects suite renames without a ledger update"
}

test_deleting_ledger_does_not_authorize_decrease() {
    repo=$(new_repo deleted-ledger)
    write_two_tests "$repo"
    sed -i.bak -e 's/baseline_swift_tests = 1/baseline_swift_tests = 2/' -e 's/legacy_declaration_count = 1/legacy_declaration_count = 2/' "$repo/.scratch/rust-core-rewrite/test-ledger.toml"
    rm -f "$repo/.scratch/rust-core-rewrite/test-ledger.toml.bak"
    commit_baseline "$repo"
    install_hook "$repo"
    write_one_test "$repo"
    git -C "$repo" rm -q .scratch/rust-core-rewrite/test-ledger.toml
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_fails "$repo" "migration ledger is missing"
    pass "does not treat deleting the ledger as documentation"
}




test_missing_evidence_path_is_rejected() {
    repo=$(new_repo missing-evidence-path)
    cat > "$repo/.scratch/rust-core-rewrite/test-ledger.toml" <<'LEDGER'
schema_version = 1
phase = "complete"
baseline_swift_tests = 1
baseline_swift_suites = 1

[[suite]]
id = "sample"
legacy_paths = ["Tests/SampleTests.swift"]
legacy_declaration_count = 1
contracts = ["sample.contract"]
owner = "spool-domain"
disposition = "R"
replacement = ["rust: sample.contract"]
evidence = ["scripts/does-not-exist"]
coverage_retained = true
LEDGER
    if output=$(cd "$repo" && ./scripts/check-ledger 2>&1); then
        fail "expected missing evidence path to fail"
    fi
    case "$output" in
        *"evidence is not executable"*) ;;
        *) fail "missing evidence path failure did not explain executable evidence" ;;
    esac
    pass "rejects evidence paths that do not exist"
}

test_complete_phase_requires_evidence() {
    repo=$(new_repo complete-without-evidence)
    cat > "$repo/.scratch/rust-core-rewrite/test-ledger.toml" <<'LEDGER'
schema_version = 1
phase = "complete"
baseline_swift_tests = 1
baseline_swift_suites = 1

[[suite]]
id = "sample"
legacy_paths = ["Tests/SampleTests.swift"]
legacy_declaration_count = 1
contracts = ["sample.contract"]
owner = "spool-domain"
disposition = "R"
replacement = ["rust: sample.contract"]
evidence = []
coverage_retained = true
LEDGER
    if output=$(cd "$repo" && ./scripts/check-ledger 2>&1); then
        fail "expected complete-phase empty evidence to fail"
    fi
    case "$output" in
        *"evidence is empty"*) ;;
        *) fail "complete-phase evidence failure did not explain the missing evidence" ;;
    esac
    pass "requires terminal evidence when the ledger is complete"
}

test_complete_phase_rejects_pending() {
    repo=$(new_repo complete-with-pending)
    sed -i.bak 's/phase = "migration"/phase = "complete"/' "$repo/.scratch/rust-core-rewrite/test-ledger.toml"
    rm -f "$repo/.scratch/rust-core-rewrite/test-ledger.toml.bak"
    if output=$(cd "$repo" && ./scripts/check-ledger 2>&1); then
        fail "expected complete-phase pending ledger to fail"
    fi
    case "$output" in
        *"phase=complete still has unfinished suites"*) ;;
        *) fail "complete-phase failure did not explain pending suites" ;;
    esac
    pass "rejects pending suites when the ledger is complete"
}

test_counts_test_declarations_only
test_worktree_rust_test_rename_without_ledger_is_rejected
test_rust_test_removal_without_ledger_is_rejected
test_rust_test_removal_with_recorded_evidence_is_allowed
test_equal_count_test_replacement_is_rejected
test_suite_identity_rename_is_rejected
test_decrease_without_ledger_is_rejected
test_decrease_with_updated_ledger_is_allowed
test_empty_replacement_evidence_is_rejected
test_rename_without_ledger_is_rejected
test_deleting_ledger_does_not_authorize_decrease
test_missing_evidence_path_is_rejected
test_complete_phase_requires_evidence
test_complete_phase_rejects_pending
printf '%s hook test(s) passed.\n' "$passes"
