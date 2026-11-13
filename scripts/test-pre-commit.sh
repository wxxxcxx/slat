#!/bin/sh
# Exercises the repository pre-commit hook through real Git commits in throwaway repos.
set -eu

repo_root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
hook_path="$repo_root/.githooks/pre-commit"
tmp_root=$(mktemp -d "${TMPDIR:-/tmp}/spool-pre-commit-tests.XXXXXX")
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
    mkdir -p "$repo/Tests" "$repo/.scratch/test-surface-deepening"
    git -C "$repo" init -q
    git -C "$repo" config user.name "Hook Test"
    git -C "$repo" config user.email "hook-test@example.invalid"
    git -C "$repo" config commit.gpgsign false
    printf '# Test migration ledger\n' > "$repo/.scratch/test-surface-deepening/spec.md"
    printf '%s\n' "$repo"
}

install_hook() {
    repo=$1
    test -f "$hook_path" || fail "missing hook source at ${hook_path#$repo_root/}"
    cp "$hook_path" "$repo/.git/hooks/pre-commit"
    chmod +x "$repo/.git/hooks/pre-commit"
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
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}

    func testLegacyNameIsNotADeclaration() {}
}
SWIFT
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
    pass "counts @Test declarations without double-counting func test names"
}

test_decrease_without_ledger_is_rejected() {
    repo=$(new_repo decrease-without-ledger)
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}

    @Test("removed")
    func removed() {}
}
SWIFT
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
    assert_commit_fails "$repo" \
        "@Test declarations: 2 -> 1" \
        "migration ledger was not updated"
    pass "rejects a declaration decrease when the ledger is unchanged"
}

test_decrease_with_updated_ledger_is_allowed() {
    repo=$(new_repo decrease-with-ledger)
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}

    @Test("replaced")
    func replaced() {}
}
SWIFT
    commit_baseline "$repo"
    install_hook "$repo"

    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}
}
SWIFT
    cat >> "$repo/.scratch/test-surface-deepening/spec.md" <<'MARKDOWN'

| Removed | Replacement | Coverage |
| --- | --- | --- |
| `replaced` | `kept` scenario | retained |
MARKDOWN
    git -C "$repo" add Tests/SampleTests.swift .scratch/test-surface-deepening/spec.md
    assert_commit_succeeds "$repo" \
        "@Test declarations: 2 -> 1" \
        "migration ledger updated"
    output=$(git -C "$repo" show --format= --name-only HEAD)
    case "$output" in
        *".scratch/test-surface-deepening/spec.md"*) ;;
        *) fail "ledger update was not committed" ;;
    esac
    pass "allows a declaration decrease recorded in the same commit"
}

test_deleting_ledger_does_not_authorize_decrease() {
    repo=$(new_repo deleted-ledger)
    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}

    @Test("removed")
    func removed() {}
}
SWIFT
    commit_baseline "$repo"
    install_hook "$repo"

    cat > "$repo/Tests/SampleTests.swift" <<'SWIFT'
import Testing

@Suite struct SampleTests {
    @Test("kept")
    func kept() {}
}
SWIFT
    rm "$repo/.scratch/test-surface-deepening/spec.md"
    git -C "$repo" add Tests/SampleTests.swift .scratch/test-surface-deepening/spec.md
    assert_commit_fails "$repo" \
        "@Test declarations: 2 -> 1" \
        "migration ledger is missing"
    pass "does not treat deleting the ledger as a documented decrease"
}

test_counts_test_declarations_only
test_decrease_without_ledger_is_rejected
test_decrease_with_updated_ledger_is_allowed
test_deleting_ledger_does_not_authorize_decrease
printf '%s hook test(s) passed.\n' "$passes"
